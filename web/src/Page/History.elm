module Page.History exposing (Model, Msg(..), init, goTo, subscriptions, update, view)

{-| The scans and audit runs, newest first, a page at a time, the page number
in the URL.

A running scan is followed live: its progress over the event stream replaces
its entry, if it's newer (see `Freshness`). When a job starts or finishes, or
the stream catches up, the page fetches its entries again.

@docs Model, Msg, init, goTo, subscriptions, update, view

-}

import Api
import Api.Audit as Audit
import Api.Event as Event
import Api.History as History exposing (Entry)
import Api.Preferences exposing (Preferences)
import Api.Scan as Scan exposing (Scan)
import EventStream
import Format
import Freshness
import Html exposing (Html, a, div, li, p, text)
import Html.Attributes exposing (attribute, class)
import Html.Events exposing (onClick)
import Html.Keyed
import Remote exposing (Remote(..))
import Route
import Time
import Ui.Badge as Badge
import Ui.Button as Button
import Ui.Page
import Ui.Pagination
import Ui.Scan



-- MODEL


type alias Model =
    { page : Int
    , entries : Remote (Api.Page Entry)

    -- Counts the requests. Only the latest one's answer is taken.
    , request : Int
    }


init : Int -> ( Model, Cmd Msg )
init page =
    fetch { page = page, entries = Loading, request = 0 }


{-| Shows another page.
-}
goTo : Int -> Model -> ( Model, Cmd Msg )
goTo page model =
    fetch { model | page = page, entries = Loading }


fetch : Model -> ( Model, Cmd Msg )
fetch model =
    let
        number =
            model.request + 1
    in
    ( { model | request = number }, History.list model.page (GotEntries number) )


subscriptions : Sub Msg
subscriptions =
    EventStream.listen StreamUpdated



-- UPDATE


type Msg
    = GotEntries Int (Result Api.Error (Api.Page Entry))
    | ReloadClicked
    | StreamUpdated EventStream.Message


update : Msg -> Model -> ( Model, Cmd Msg )
update msg model =
    case msg of
        GotEntries number result ->
            if number == model.request then
                ( { model | entries = Remote.fromResult result }, Cmd.none )

            else
                ( model, Cmd.none )

        ReloadClicked ->
            fetch { model | entries = Loading }

        StreamUpdated (EventStream.Received event) ->
            case event of
                Event.ScanProgress scan ->
                    ( { model | entries = Remote.map (\page -> { page | results = List.map (follow scan) page.results }) model.entries }
                    , Cmd.none
                    )

                Event.LibraryScanStarted ->
                    -- Progress follows, once a second.
                    ( model, Cmd.none )

                _ ->
                    -- A job started or finished (which changes the list), or
                    -- events were missed.
                    fetch model

        StreamUpdated EventStream.Opened ->
            fetch model

        StreamUpdated EventStream.Lost ->
            ( model, Cmd.none )


{-| The scan, in place of its entry, if it's newer news of it.
-}
follow : Scan -> Entry -> Entry
follow news entry =
    case entry of
        History.Scan known ->
            if known.id == news.id && Freshness.isNewer (Just (asJob known)) (asJob news) then
                History.Scan news

            else
                entry

        History.AuditRun _ ->
            entry


asJob : Scan -> Freshness.Job Scan.Id
asJob scan =
    { id = scan.id, startedAt = scan.startedAt, isRunning = Scan.isRunning scan }



-- VIEW


view : Preferences -> Model -> Html Msg
view preferences model =
    div []
        [ Ui.Page.header
            { title = "History"
            , description = Just "The scans and audit runs, newest first."
            , actions = []
            }
        , div [ class "mt-8" ]
            [ case model.entries of
                Loading ->
                    p [ class "text-sm text-gray-500" ] [ text "Loading the history…" ]

                Failed error ->
                    Ui.Page.errorBanner ("Couldn't load the history: " ++ Api.describeError error)
                        [ Button.view Button.Secondary [ onClick ReloadClicked ] "Try again" ]

                Loaded page ->
                    if page.total == 0 then
                        Ui.Page.empty "Nothing has run yet. Scans start from the Libraries page, and audit runs from the Audits page."

                    else
                        div []
                            [ if List.isEmpty page.results then
                                -- Past the end: the URL was typed.
                                Ui.Page.empty "There's nothing on this page."

                              else
                                -- Keyed by job, so that a job started since doesn't
                                -- take over the rows (and the focus) of the ones after.
                                Html.Keyed.ul [ attribute "role" "list", class "space-y-4" ]
                                    (List.map (\entry -> ( entryKey entry, viewEntry preferences entry )) page.results)
                            , Ui.Pagination.view preferences
                                { toRoute = \number -> Route.History { page = number }
                                , total = jobCount preferences
                                }
                                page
                            ]
            ]
        ]


entryKey : Entry -> String
entryKey entry =
    case entry of
        History.Scan scan ->
            "scan-" ++ Scan.idToString scan.id

        History.AuditRun run ->
            "audit-run-" ++ Audit.runIdToString run.id


jobCount : Preferences -> Int -> String
jobCount preferences n =
    if n == 1 then
        "1 job"

    else
        Format.count preferences n ++ " jobs"


viewEntry : Preferences -> Entry -> Html msg
viewEntry preferences entry =
    li [ class "rounded-lg bg-white px-6 py-5 shadow-xs ring-1 ring-gray-900/5" ]
        (case entry of
            History.Scan scan ->
                [ entryHeader preferences
                    { title = scanTitle scan
                    , status = scanStatus scan
                    , startedAt = scan.startedAt
                    , finishedAt = scan.finishedAt
                    }
                , case scan.error of
                    Just error ->
                        p [ class "mt-2 text-sm text-red-700" ] [ text ("Couldn't finish the scan: " ++ error) ]

                    Nothing ->
                        text ""
                , div [ class "mt-3" ] [ Ui.Scan.libraries preferences scan.libraries ]
                ]

            History.AuditRun run ->
                [ entryHeader preferences
                    { title = "Audit run"
                    , status = runStatus run
                    , startedAt = run.startedAt
                    , finishedAt = run.finishedAt
                    }
                , case ( run.error, run.findingCount ) of
                    ( Just error, _ ) ->
                        p [ class "mt-2 text-sm text-red-700" ] [ text ("Couldn't run the audits: " ++ error) ]

                    ( Nothing, Just count ) ->
                        p [ class "mt-2 text-sm text-gray-700" ]
                            [ text (findings preferences count ++ " ")
                            , a [ Route.href Route.Audits, class "font-semibold text-indigo-600 hover:text-indigo-500" ] [ text "See the audits →" ]
                            ]

                    ( Nothing, Nothing ) ->
                        text ""
                ]
        )


entryHeader : Preferences -> { title : String, status : Html msg, startedAt : Time.Posix, finishedAt : Maybe Time.Posix } -> Html msg
entryHeader preferences entry =
    div [ class "flex items-center justify-between gap-x-6" ]
        [ div [ class "flex min-w-0 items-center gap-x-3" ]
            [ p [ class "truncate text-sm/6 font-semibold text-gray-900" ] [ text entry.title ]
            , entry.status
            ]
        , p [ class "flex-none text-sm text-gray-500" ]
            (Format.dateTime preferences entry.startedAt
                :: (case entry.finishedAt of
                        Just finishedAt ->
                            [ text (" · took " ++ took entry.startedAt finishedAt) ]

                        Nothing ->
                            []
                   )
            )
        ]


{-| "Scan of Movies", or of every enabled library.
-}
scanTitle : Scan -> String
scanTitle scan =
    case ( scan.libraryId, scan.libraries ) of
        ( Just _, [ library ] ) ->
            "Scan of " ++ library.libraryName

        ( Just _, _ ) ->
            "Scan of one library"

        ( Nothing, _ ) ->
            "Scan of all libraries"


scanStatus : Scan -> Html msg
scanStatus scan =
    case scan.status of
        Scan.Running ->
            if scan.isCancelling then
                Badge.view Badge.Indigo "Cancelling"

            else
                Badge.view Badge.Indigo "Running"

        Scan.Completed ->
            Badge.view Badge.Green "Completed"

        Scan.Cancelled ->
            Badge.view Badge.Gray "Cancelled"

        Scan.Failed ->
            Badge.view Badge.Red "Failed"


runStatus : Audit.Run -> Html msg
runStatus run =
    case run.status of
        Audit.Running ->
            Badge.view Badge.Indigo "Running"

        Audit.Completed ->
            Badge.view Badge.Green "Completed"

        Audit.Failed ->
            Badge.view Badge.Red "Failed"


{-| "No findings", "1 finding", "28 findings": a file once per audit it
breaks.
-}
findings : Preferences -> Int -> String
findings preferences count =
    case count of
        0 ->
            "No findings."

        1 ->
            "1 finding."

        n ->
            Format.count preferences n ++ " findings."


{-| How long a job took: "4m 12s", or "under a second".
-}
took : Time.Posix -> Time.Posix -> String
took startedAt finishedAt =
    let
        ms =
            Time.posixToMillis finishedAt - Time.posixToMillis startedAt
    in
    if ms < 1000 then
        "under a second"

    else
        Format.duration ms
