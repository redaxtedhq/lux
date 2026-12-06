module Page.Audits exposing (Model, Msg, init, subscriptions, update, view)

{-| Lists the audits with how many files break each, and runs them.

A run happens on the server, as a background job like a scan, and is quick.
The page follows it over the event stream, and fetches the audits again for
their new counts once it has finished, or once a scan has (files may have
changed since the findings).

-}

import Api
import Api.Audit as Audit exposing (Audit, Overview, Run)
import Api.Event as Event
import Api.Preferences exposing (Preferences)
import EventStream
import Format
import Freshness
import Html exposing (Html, a, div, h2, li, p, span, text, ul)
import Html.Attributes exposing (attribute, class, disabled)
import Html.Events exposing (onClick)
import Process
import Remote exposing (Remote(..))
import Route
import Task
import Ui.Audit
import Ui.Button as Button
import Ui.Icon as Icon
import Ui.Page



-- MODEL


type alias Model =
    { overview : Remote Overview

    -- Counts the requests for the overview. A response is taken only if it
    -- answers the latest, so an older one can't undo a newer one.
    , overviewRequest : Int

    -- The latest run the page knows of: the one in progress, or the last to
    -- finish. A failed one is shown, to say why, unless it's dismissed.
    , run : Maybe Run
    , dismissed : Maybe Audit.RunId

    -- The latest run the event stream said has finished, whether or not it's
    -- known how: news that it runs is out of date.
    , ended : Maybe Audit.RunId
    , isStarting : Bool

    -- Counts the times the page has caught up with the server (see
    -- `catchUp`). Answers about runs asked for before the latest are ignored.
    , epoch : Int
    , isRetryScheduled : Bool

    -- What went wrong with the last request about runs, if anything.
    , runProblem : Maybe String
    }


init : ( Model, Cmd Msg )
init =
    ( { overview = Loading
      , overviewRequest = 0
      , run = Nothing
      , dismissed = Nothing
      , ended = Nothing
      , isStarting = False
      , epoch = 0
      , isRetryScheduled = False
      , runProblem = Nothing
      }
      -- The overview comes once the answer about a run in progress is in.
      -- Asked for at the same time, the two could straddle a run's end: the
      -- old counts, and no run to follow to the new ones.
    , Audit.activeRun (GotActiveRun 0)
    )


{-| Asks for the overview, superseding any request still on its way.
-}
fetchOverview : Model -> ( Model, Cmd Msg )
fetchOverview model =
    let
        number =
            model.overviewRequest + 1
    in
    ( { model | overviewRequest = number }, Audit.overview (GotOverview number) )


{-| The event stream, which says when what the page shows has changed.
-}
subscriptions : Sub Msg
subscriptions =
    EventStream.listen StreamUpdated



-- UPDATE


type Msg
    = GotOverview Int (Result Api.Error Overview)
    | ReloadClicked
      -- Answers about runs carry the epoch they were asked in (see `catchUp`).
    | GotActiveRun Int (Result Api.Error (Maybe Run))
    | RunClicked
    | GotStarted Int (Result Api.Error Run)
    | StreamUpdated EventStream.Message
    | GotRun Int Audit.RunId (Result Api.Error Run)
    | RetryTicked
    | DismissClicked


update : Msg -> Model -> ( Model, Cmd Msg )
update msg model =
    case msg of
        GotOverview number result ->
            if number == model.overviewRequest then
                ( { model | overview = Remote.fromResult result }, Cmd.none )

            else
                ( model, Cmd.none )

        ReloadClicked ->
            fetchOverview { model | overview = Loading }

        GotActiveRun epoch result ->
            if epoch /= model.epoch then
                -- From before the stream reopened: the catch-up asked again.
                ( model, Cmd.none )

            else
                let
                    ( caughtUp, runCmd ) =
                        case result of
                            Ok (Just run) ->
                                adopt run model

                            Ok Nothing ->
                                case model.run of
                                    Just run ->
                                        if Audit.isRunning run then
                                            -- It ended unseen: find out how.
                                            ( model, getRun run.id model )

                                        else
                                            ( model, Cmd.none )

                                    Nothing ->
                                        ( model, Cmd.none )

                            Err error ->
                                retryLater
                                    { model | runProblem = Just ("Couldn't check for a run in progress: " ++ Api.describeError error) }

                    ( fetching, overviewCmd ) =
                        fetchOverview caughtUp
                in
                ( fetching, Cmd.batch [ runCmd, overviewCmd ] )

        RunClicked ->
            if isRunning model then
                ( model, Cmd.none )

            else
                ( { model | isStarting = True, runProblem = Nothing }
                , Audit.startRun (GotStarted model.epoch)
                )

        GotStarted epoch (Ok run) ->
            let
                started =
                    { model | isStarting = False }
            in
            if epoch == model.epoch then
                adopt run started

            else
                -- Asked before the stream reopened, so it may be out of date;
                -- the catch-up didn't ask about it if it has finished since.
                ( started, getRun run.id started )

        GotStarted _ (Err error) ->
            let
                refused =
                    { model
                        | isStarting = False
                        , runProblem = Just ("Couldn't run the audits: " ++ Api.describeError error)
                    }
            in
            case problemCode error of
                Just "audit_running" ->
                    -- Started elsewhere: follow that one.
                    catchUp refused

                _ ->
                    ( refused, Cmd.none )

        StreamUpdated (EventStream.Received event) ->
            case event of
                Event.AuditRunStarted id ->
                    ( model, getRun id model )

                Event.AuditRunFinished id status ->
                    let
                        ended =
                            { model | ended = Just id }
                    in
                    if status == Audit.Completed then
                        -- Its findings are in, whether or not this run turns
                        -- out to be the latest the page knows of.
                        let
                            ( fetching, overviewCmd ) =
                                fetchOverview ended
                        in
                        ( fetching, Cmd.batch [ overviewCmd, getRun id fetching ] )

                    else
                        ( ended, getRun id ended )

                Event.ScanFinished _ ->
                    -- Files may have changed since the findings.
                    fetchOverview model

                Event.Resync ->
                    catchUp model

                _ ->
                    ( model, Cmd.none )

        StreamUpdated EventStream.Opened ->
            catchUp model

        StreamUpdated EventStream.Lost ->
            ( model, Cmd.none )

        GotRun epoch id result ->
            if epoch /= model.epoch then
                ( model, Cmd.none )

            else
                case result of
                    Ok run ->
                        adopt run model

                    Err error ->
                        if isKnownFinished id model then
                            ( model, Cmd.none )

                        else
                            retryLater
                                { model | runProblem = Just ("Couldn't check on the audits: " ++ Api.describeError error) }

        RetryTicked ->
            catchUp { model | isRetryScheduled = False }

        DismissClicked ->
            -- The run is kept, hidden, so that late news of it is still
            -- recognized as late.
            ( { model | dismissed = Maybe.map .id model.run, runProblem = Nothing }, Cmd.none )


getRun : Audit.RunId -> Model -> Cmd Msg
getRun id model =
    Audit.getRun id (GotRun model.epoch id)


{-| Takes in news of a run, from a response or the event stream, unless it's
older than what the page knows (see `Freshness`). Once one has completed, the
audits are fetched again for its counts; one that failed is shown, to say why.
-}
adopt : Run -> Model -> ( Model, Cmd Msg )
adopt run model =
    if not (Freshness.isNewer (Maybe.map asJob model.run) (asJob run)) then
        ( model, Cmd.none )

    else if Audit.isRunning run && model.ended == Just run.id then
        -- Asked before it ended.
        ( model, Cmd.none )

    else
        let
            news =
                { model | run = Just run, runProblem = Nothing }
        in
        if run.status == Audit.Completed then
            fetchOverview news

        else
            ( news, Cmd.none )


asJob : Run -> Freshness.Job Audit.RunId
asJob run =
    { id = run.id, startedAt = run.startedAt, isRunning = Audit.isRunning run }


{-| Fetches again what may have changed while the event stream was closed:
the run in progress (which tells whether the one followed has ended), then
the overview, and the last run heard to have ended if how isn't known yet.
Answers about runs asked for before this are ignored from now on: this asks
again, and they may be older than what it learns.
-}
catchUp : Model -> ( Model, Cmd Msg )
catchUp model =
    let
        epoch =
            model.epoch + 1

        caughtUp =
            { model | epoch = epoch }
    in
    ( caughtUp
    , Cmd.batch
        [ Audit.activeRun (GotActiveRun epoch)
        , case model.ended of
            Just id ->
                if isKnownFinished id model then
                    Cmd.none

                else
                    getRun id caughtUp

            Nothing ->
                Cmd.none
        ]
    )


{-| Catches up again in a few seconds, after a request about runs failed.
Without it, a run whose end was heard but couldn't be fetched would show as
running until the stream reopened.
-}
retryLater : Model -> ( Model, Cmd Msg )
retryLater model =
    if model.isRetryScheduled then
        ( model, Cmd.none )

    else
        ( { model | isRetryScheduled = True }
        , Process.sleep 5000 |> Task.perform (\_ -> RetryTicked)
        )


{-| How run `id` ended is known: news of it can't change what's shown.
-}
isKnownFinished : Audit.RunId -> Model -> Bool
isKnownFinished id model =
    case model.run of
        Just run ->
            run.id == id && not (Audit.isRunning run)

        Nothing ->
            False


{-| A run is in progress, or about to be.
-}
isRunning : Model -> Bool
isRunning model =
    model.isStarting || Maybe.withDefault False (Maybe.map Audit.isRunning model.run)


problemCode : Api.Error -> Maybe String
problemCode error =
    case error of
        Api.Rejected problem ->
            Just problem.code

        _ ->
            Nothing



-- VIEW


view : Preferences -> Model -> Html Msg
view preferences model =
    div []
        [ Ui.Page.header
            { title = "Audits"
            , description = Just "Rules your media files should follow, and the files that break them."
            , actions =
                [ Button.view Button.Primary
                    [ onClick RunClicked, disabled (isRunning model) ]
                    (if isRunning model then
                        "Running…"

                     else
                        "Run audits"
                    )
                ]
            }
        , case model.runProblem of
            Just problem ->
                div [ class "mt-8" ] [ Ui.Page.errorBanner problem [] ]

            Nothing ->
                text ""
        , case model.run of
            Just run ->
                if run.status == Audit.Failed && model.dismissed /= Just run.id then
                    div [ class "mt-8" ]
                        [ Ui.Page.errorBanner
                            ("Couldn't run the audits: " ++ Maybe.withDefault "it failed" run.error ++ ". The findings below are from the last run that completed.")
                            [ Button.view Button.Secondary [ onClick DismissClicked ] "Dismiss" ]
                        ]

                else
                    text ""

            Nothing ->
                text ""
        , div [ class "mt-8" ] [ viewOverview preferences model ]
        ]


viewOverview : Preferences -> Model -> Html Msg
viewOverview preferences model =
    case model.overview of
        Loading ->
            p [ class "text-sm text-gray-500" ] [ text "Loading the audits…" ]

        Failed error ->
            Ui.Page.errorBanner ("Couldn't load the audits: " ++ Api.describeError error)
                [ Button.view Button.Secondary [ onClick ReloadClicked ] "Try again" ]

        Loaded overview ->
            div []
                [ p [ attribute "role" "status", class "text-sm text-gray-500" ]
                    (lastRun preferences model overview)
                , if overview.isOutdated && not (isRunning model) then
                    p [ class "mt-2 text-sm text-yellow-800" ]
                        [ text "Files have been added or changed since then, so some findings may be out of date. Run the audits again to bring them up to date." ]

                  else
                    text ""
                , ul
                    [ attribute "role" "list"
                    , class "mt-4 divide-y divide-gray-100 rounded-lg bg-white shadow-xs ring-1 ring-gray-900/5"
                    ]
                    (List.map (viewAudit preferences) overview.audits)
                ]


lastRun : Preferences -> Model -> Overview -> List (Html msg)
lastRun preferences model overview =
    if isRunning model then
        [ text "Running the audits…" ]

    else
        case overview.lastRun of
            Just run ->
                let
                    finished =
                        Maybe.withDefault run.startedAt run.finishedAt
                in
                [ text "Last run "
                , Format.dateTime preferences finished
                ]

            Nothing ->
                [ text "The audits haven't run yet. Run them to check your files." ]


viewAudit : Preferences -> Audit -> Html msg
viewAudit preferences audit =
    li [ class "relative flex items-center justify-between gap-x-6 px-6 py-5 hover:bg-gray-50" ]
        [ div [ class "min-w-0" ]
            [ div [ class "flex items-center gap-x-3" ]
                [ h2 [ class "text-sm/6 font-semibold text-gray-900" ]
                    [ a [ Route.href (Route.Audit { slug = audit.slug, page = 1 }) ]
                        [ span [ class "absolute inset-0" ] []
                        , text audit.name
                        ]
                    ]
                , Ui.Audit.severity audit.severity
                ]
            , p [ class "mt-1 text-sm text-gray-500" ] [ text audit.description ]
            ]
        , div [ class "flex flex-none items-center gap-x-4" ]
            [ p
                [ class "text-sm whitespace-nowrap"
                , class
                    (if Maybe.withDefault 0 audit.findingCount > 0 then
                        "font-medium text-gray-900"

                     else
                        "text-gray-500"
                    )
                ]
                [ text (Ui.Audit.findingCount preferences audit.findingCount) ]
            , Icon.view "size-5 text-gray-400" Icon.forward
            ]
        ]
