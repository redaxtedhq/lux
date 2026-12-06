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
import EventStream
import Format
import Html exposing (Html, a, div, h2, li, p, span, text, ul)
import Html.Attributes exposing (attribute, class, disabled)
import Html.Events exposing (onClick)
import Iso8601
import Remote exposing (Remote(..))
import Route
import Time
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

    -- The run being followed: one in progress, or one that failed and
    -- hasn't been dismissed.
    , run : Maybe Run

    -- The latest run known to have finished, so that late news of it can't
    -- bring it back as running once it has been let go.
    , settled : Maybe Run
    , isStarting : Bool

    -- What went wrong with the last request about runs, if anything.
    , runProblem : Maybe String
    }


init : ( Model, Cmd Msg )
init =
    ( { overview = Loading
      , overviewRequest = 0
      , run = Nothing
      , settled = Nothing
      , isStarting = False
      , runProblem = Nothing
      }
      -- The overview comes once the answer about a run in progress is in.
      -- Asked for at the same time, the two could straddle a run's end: the
      -- old counts, and no run to follow to the new ones.
    , Audit.activeRun GotActiveRun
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
    | GotActiveRun (Result Api.Error (Maybe Run))
    | RunClicked
    | GotStarted (Result Api.Error Run)
    | StreamUpdated EventStream.Message
    | GotRun Audit.RunId (Result Api.Error Run)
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

        GotActiveRun (Ok (Just run)) ->
            let
                ( following, runCmd ) =
                    adopt run model

                ( fetching, overviewCmd ) =
                    fetchOverview following
            in
            ( fetching, Cmd.batch [ runCmd, overviewCmd ] )

        GotActiveRun (Ok Nothing) ->
            fetchOverview model

        GotActiveRun (Err error) ->
            fetchOverview
                { model | runProblem = Just ("Couldn't check for a run in progress: " ++ Api.describeError error) }

        RunClicked ->
            if isRunning model then
                ( model, Cmd.none )

            else
                ( { model | isStarting = True, run = Nothing, runProblem = Nothing }
                , Audit.startRun GotStarted
                )

        GotStarted (Ok run) ->
            adopt run { model | isStarting = False }

        GotStarted (Err error) ->
            ( { model
                | isStarting = False
                , runProblem = Just ("Couldn't run the audits: " ++ Api.describeError error)
              }
            , case problemCode error of
                Just "audit_running" ->
                    -- Started elsewhere: follow that one.
                    Audit.activeRun GotActiveRun

                _ ->
                    Cmd.none
            )

        StreamUpdated (EventStream.Received event) ->
            case event of
                Event.AuditRunStarted id ->
                    ( model, Audit.getRun id (GotRun id) )

                Event.AuditRunFinished id _ ->
                    ( model, Audit.getRun id (GotRun id) )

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

        GotRun _ (Ok run) ->
            adopt run model

        GotRun id (Err error) ->
            if isFollowing id model then
                -- Cleared by the next news of the run, or once the stream
                -- reopens.
                ( { model | runProblem = Just ("Couldn't check on the audits: " ++ Api.describeError error) }
                , Cmd.none
                )

            else
                -- Late: the run has finished.
                ( model, Cmd.none )

        DismissClicked ->
            ( { model | run = Nothing, runProblem = Nothing }, Cmd.none )


{-| Takes in news of a run, from a response or the event stream, unless it's
older than what's shown: a late answer can't take a finished run back to
running, or replace a newer run with an older one. One that has completed is
let go, and the audits are fetched again for its counts; one that failed
stays, to show why.
-}
adopt : Run -> Model -> ( Model, Cmd Msg )
adopt run model =
    let
        isNewer =
            case model.run of
                Just current ->
                    if current.id == run.id then
                        Audit.isRunning current

                    else
                        -- One run at a time, so a later one is newer.
                        Time.posixToMillis run.startedAt > Time.posixToMillis current.startedAt

                Nothing ->
                    -- Completed runs are let go, so this may be late news of
                    -- one whose counts are already shown, or are on their way.
                    not (isSettled run model)
    in
    if not isNewer then
        ( model, Cmd.none )

    else
        let
            news =
                { model | runProblem = Nothing, settled = settle run model.settled }
        in
        case run.status of
            Audit.Running ->
                ( { news | run = Just run }, Cmd.none )

            Audit.Completed ->
                fetchOverview { news | run = Nothing }

            Audit.Failed ->
                ( { news | run = Just run }, Cmd.none )


{-| Fetches again what may have changed while the event stream was closed:
the run being followed, or the one running now, and the overview.
-}
catchUp : Model -> ( Model, Cmd Msg )
catchUp model =
    case model.run of
        Just run ->
            if Audit.isRunning run then
                ( model, Audit.getRun run.id (GotRun run.id) )

            else
                ( model, Audit.activeRun GotActiveRun )

        Nothing ->
            ( model, Audit.activeRun GotActiveRun )


{-| The latest run known to have finished, if `run` has.
-}
settle : Run -> Maybe Run -> Maybe Run
settle run settled =
    if Audit.isRunning run then
        settled

    else
        case settled of
            Just known ->
                if Time.posixToMillis run.startedAt >= Time.posixToMillis known.startedAt then
                    Just run

                else
                    settled

            Nothing ->
                Just run


{-| `run` has started no later than the latest run known to have finished:
it has finished too, and that's been taken in.
-}
isSettled : Run -> Model -> Bool
isSettled run model =
    case model.settled of
        Just known ->
            Time.posixToMillis run.startedAt <= Time.posixToMillis known.startedAt

        Nothing ->
            False


{-| Run `id` is the one being followed, and is still running.
-}
isFollowing : Audit.RunId -> Model -> Bool
isFollowing id model =
    case model.run of
        Just current ->
            current.id == id && Audit.isRunning current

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


view : Time.Zone -> Model -> Html Msg
view zone model =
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
                if run.status == Audit.Failed then
                    div [ class "mt-8" ]
                        [ Ui.Page.errorBanner
                            ("Couldn't run the audits: " ++ Maybe.withDefault "it failed" run.error ++ ". The findings below are from the last run that completed.")
                            [ Button.view Button.Secondary [ onClick DismissClicked ] "Dismiss" ]
                        ]

                else
                    text ""

            Nothing ->
                text ""
        , div [ class "mt-8" ] [ viewOverview zone model ]
        ]


viewOverview : Time.Zone -> Model -> Html Msg
viewOverview zone model =
    case model.overview of
        Loading ->
            p [ class "text-sm text-gray-500" ] [ text "Loading the audits…" ]

        Failed error ->
            Ui.Page.errorBanner ("Couldn't load the audits: " ++ Api.describeError error)
                [ Button.view Button.Secondary [ onClick ReloadClicked ] "Try again" ]

        Loaded overview ->
            div []
                [ p [ attribute "role" "status", class "text-sm text-gray-500" ]
                    (lastRun zone model overview)
                , if overview.isOutdated && not (isRunning model) then
                    p [ class "mt-2 text-sm text-yellow-800" ]
                        [ text "Files have been added or changed since then, so some findings may be out of date. Run the audits again to bring them up to date." ]

                  else
                    text ""
                , ul
                    [ attribute "role" "list"
                    , class "mt-4 divide-y divide-gray-100 rounded-lg bg-white shadow-xs ring-1 ring-gray-900/5"
                    ]
                    (List.map viewAudit overview.audits)
                ]


lastRun : Time.Zone -> Model -> Overview -> List (Html msg)
lastRun zone model overview =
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
                , Html.node "time" [ attribute "datetime" (Iso8601.fromTime finished) ] [ text (Format.dateTime zone finished) ]
                ]

            Nothing ->
                [ text "The audits haven't run yet. Run them to check your files." ]


viewAudit : Audit -> Html msg
viewAudit audit =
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
                [ text (Ui.Audit.findingCount audit.findingCount) ]
            , Icon.view "size-5 text-gray-400" Icon.forward
            ]
        ]
