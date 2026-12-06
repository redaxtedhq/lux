module Page.Audits exposing (Model, Msg, init, subscriptions, update, view)

{-| Lists the audits with how many files break each, and runs them.

A run happens on the server, as a background job like a scan, and is quick.
The page follows it by asking every second until it finishes, then fetches
the audits again for their new counts.

-}

import Api
import Api.Audit as Audit exposing (Audit, Overview, Run)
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

    -- The run being followed: one in progress, or one that failed and
    -- hasn't been dismissed.
    , run : Maybe Run
    , isStarting : Bool

    -- What went wrong with the last request about runs, if anything.
    , runProblem : Maybe String
    }


init : ( Model, Cmd Msg )
init =
    ( { overview = Loading
      , run = Nothing
      , isStarting = False
      , runProblem = Nothing
      }
    , Cmd.batch [ Audit.overview GotOverview, Audit.activeRun GotActiveRun ]
    )


{-| Asks after the run in progress every second. Server-sent events replace
this later.
-}
subscriptions : Model -> Sub Msg
subscriptions model =
    if isRunning model then
        Time.every 1000 (\_ -> PollTicked)

    else
        Sub.none



-- UPDATE


type Msg
    = GotOverview (Result Api.Error Overview)
    | ReloadClicked
    | GotActiveRun (Result Api.Error (Maybe Run))
    | RunClicked
    | GotStarted (Result Api.Error Run)
    | PollTicked
    | GotRun Audit.RunId (Result Api.Error Run)
    | DismissClicked


update : Msg -> Model -> ( Model, Cmd Msg )
update msg model =
    case msg of
        GotOverview (Ok overview) ->
            ( { model | overview = Loaded overview }, Cmd.none )

        GotOverview (Err error) ->
            ( { model | overview = Failed error }, Cmd.none )

        ReloadClicked ->
            ( { model | overview = Loading }, Audit.overview GotOverview )

        GotActiveRun (Ok (Just run)) ->
            case model.run of
                Nothing ->
                    ( { model | run = Just run }, Cmd.none )

                Just _ ->
                    -- Already following one, which is newer than this answer.
                    ( model, Cmd.none )

        GotActiveRun (Ok Nothing) ->
            ( model, Cmd.none )

        GotActiveRun (Err error) ->
            ( { model | runProblem = Just ("Couldn't check for a run in progress: " ++ Api.describeError error) }
            , Cmd.none
            )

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

        PollTicked ->
            case model.run of
                Just run ->
                    ( model, Audit.getRun run.id (GotRun run.id) )

                Nothing ->
                    ( model, Cmd.none )

        GotRun id (Ok run) ->
            case model.run of
                Just current ->
                    if current.id == id && Audit.isRunning current then
                        adopt run { model | runProblem = Nothing }

                    else
                        -- Late: it has already finished.
                        ( model, Cmd.none )

                Nothing ->
                    ( model, Cmd.none )

        GotRun _ (Err error) ->
            -- Polling goes on, so this clears once the server answers again.
            ( { model | runProblem = Just ("Couldn't check on the audits: " ++ Api.describeError error) }
            , Cmd.none
            )

        DismissClicked ->
            ( { model | run = Nothing, runProblem = Nothing }, Cmd.none )


{-| Takes in the latest news of a run. One that has completed is let go, and
the audits are fetched again for its counts; one that failed stays, to show
why.
-}
adopt : Run -> Model -> ( Model, Cmd Msg )
adopt run model =
    case run.status of
        Audit.Running ->
            ( { model | run = Just run }, Cmd.none )

        Audit.Completed ->
            ( { model | run = Nothing }, Audit.overview GotOverview )

        Audit.Failed ->
            ( { model | run = Just run }, Cmd.none )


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
