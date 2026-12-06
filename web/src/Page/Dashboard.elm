module Page.Dashboard exposing (Model, Msg(..), init, subscriptions, update, view, share)

{-| What's in the libraries, at a glance: the totals, each library with its
last scan, what the files' main video and audio are, what the audits found,
and the files probed last.

When a library's scan, a scan or a run of the audits finishes, the page
fetches the dashboard again; until the answer is in, it shows what it had.

@docs Model, Msg, init, subscriptions, update, view, share

-}

import Api
import Api.Dashboard as Dashboard exposing (Count, Dashboard, LibraryStats, Totals)
import Api.Event as Event
import Api.Library as Library
import Api.MediaFile as MediaFile
import Api.Preferences exposing (Preferences)
import Api.Scan as Scan
import EventStream
import Format
import Html exposing (Html, a, dd, div, dl, dt, h2, h3, li, p, span, table, td, text, th, thead, tr, ul)
import Html.Attributes exposing (attribute, class, style, title)
import Html.Events exposing (onClick)
import Html.Keyed
import Remote exposing (Remote(..))
import Route
import Ui.Badge as Badge
import Ui.Button as Button
import Ui.MediaFile
import Ui.Page



-- MODEL


type alias Model =
    { dashboard : Remote Dashboard

    -- Counts the requests. Only the latest one's answer is taken.
    , request : Int
    }


init : ( Model, Cmd Msg )
init =
    fetch { dashboard = Loading, request = 0 }


fetch : Model -> ( Model, Cmd Msg )
fetch model =
    let
        number =
            model.request + 1
    in
    ( { model | request = number }, Dashboard.get (GotDashboard number) )


subscriptions : Sub Msg
subscriptions =
    EventStream.listen StreamUpdated



-- UPDATE


type Msg
    = GotDashboard Int (Result Api.Error Dashboard)
    | ReloadClicked
    | StreamUpdated EventStream.Message


update : Msg -> Model -> ( Model, Cmd Msg )
update msg model =
    case msg of
        GotDashboard number result ->
            if number == model.request then
                ( { model | dashboard = Remote.fromResult result }, Cmd.none )

            else
                ( model, Cmd.none )

        ReloadClicked ->
            fetch { model | dashboard = Loading }

        StreamUpdated message ->
            case message of
                EventStream.Received Event.LibraryScanFinished ->
                    fetch model

                EventStream.Received (Event.ScanFinished _) ->
                    fetch model

                EventStream.Received (Event.AuditRunFinished _ _) ->
                    fetch model

                EventStream.Received Event.Resync ->
                    fetch model

                EventStream.Opened ->
                    -- Whatever happened while the stream was closed was missed.
                    fetch model

                _ ->
                    ( model, Cmd.none )


{-| A count's share of `whole`, as a whole percentage for reading ("31%",
"<1%" for a share too small to round up to one) and as a fraction for a bar's
width.
-}
share : Int -> Int -> { percent : String, fraction : Float }
share part whole =
    if whole <= 0 || part <= 0 then
        { percent = "0%", fraction = 0 }

    else
        let
            fraction =
                toFloat part / toFloat whole

            rounded =
                round (fraction * 100)
        in
        { percent =
            if rounded == 0 then
                "<1%"

            else
                String.fromInt rounded ++ "%"
        , fraction = min 1 fraction
        }



-- VIEW


view : Preferences -> Model -> Html Msg
view preferences model =
    div []
        [ Ui.Page.header
            { title = "Dashboard"
            , description = Just "What's in your libraries, and what the audits found."
            , actions = []
            }
        , div [ class "mt-8" ]
            [ case model.dashboard of
                Loading ->
                    p [ class "text-sm text-gray-500" ] [ text "Loading the dashboard…" ]

                Failed error ->
                    Ui.Page.errorBanner ("Couldn't load the dashboard: " ++ Api.describeError error)
                        [ Button.view Button.Secondary [ onClick ReloadClicked ] "Try again" ]

                Loaded dashboard ->
                    if List.isEmpty dashboard.libraries then
                        noLibraries

                    else
                        viewDashboard preferences dashboard
            ]
        ]


noLibraries : Html msg
noLibraries =
    div [ class "rounded-lg border-2 border-dashed border-gray-300 p-12 text-center" ]
        [ p [ class "text-sm font-semibold text-gray-900" ] [ text "No libraries yet" ]
        , p [ class "mt-1 text-sm text-gray-500" ] [ text "Add the directories that hold your media, then scan them." ]
        , a [ Route.href Route.Libraries, class "mt-4 inline-block text-sm font-semibold text-indigo-600 hover:text-indigo-500" ]
            [ text "Go to Libraries →" ]
        ]


viewDashboard : Preferences -> Dashboard -> Html msg
viewDashboard preferences dashboard =
    div [ class "space-y-10" ]
        [ totals preferences dashboard.totals
        , section "Libraries" [ libraryTable preferences dashboard.libraries ]
        , section "Audits" [ audits preferences dashboard.audits ]
        , section "Video"
            [ breakdowns preferences
                "video"
                (sum dashboard.video.resolutions)
                [ ( "Resolution", dashboard.video.resolutions )
                , ( "HDR", dashboard.video.hdrFormats )
                , ( "Codec", dashboard.video.codecs )
                ]
            ]
        , section "Audio"
            [ breakdowns preferences
                "audio"
                (sum dashboard.audio.formats)
                [ ( "Format", dashboard.audio.formats )
                , ( "Immersive", dashboard.audio.immersive )
                , ( "Channels", dashboard.audio.layouts )
                ]
            ]
        , section "Recently probed" [ recentlyProbed preferences dashboard.recentlyProbed ]
        ]


section : String -> List (Html msg) -> Html msg
section title content =
    div []
        (h2 [ class "text-base/7 font-semibold text-gray-900" ] [ text title ] :: content)


card : String -> List (Html msg) -> Html msg
card classes =
    div [ class "rounded-lg bg-white shadow-xs ring-1 ring-gray-900/5", class classes ]



-- TOTALS


totals : Preferences -> Totals -> Html msg
totals preferences all =
    dl [ class "grid grid-cols-4 gap-4" ]
        [ tile "Files"
            (a [ Route.href Route.mediaFiles, class "hover:text-indigo-600" ] [ text (Format.count preferences all.files) ])
        , tile "Total size" (text (Format.size preferences all.sizeBytes))
        , tile "Running time" (text (Format.runningTime preferences all.durationMs))
        , tile "Probe failures"
            (if all.probeFailures > 0 then
                a [ Route.href (failures Nothing), class "text-red-700 hover:text-red-600" ]
                    [ text (Format.count preferences all.probeFailures) ]

             else
                text "0"
            )
        ]


tile : String -> Html msg -> Html msg
tile label value =
    card "px-5 py-4"
        [ dt [ class "text-sm text-gray-500" ] [ text label ]
        , dd [ class "mt-1 text-2xl font-semibold tracking-tight text-gray-900" ] [ value ]
        ]


{-| The files whose probe failed, in one library or all.
-}
failures : Maybe LibraryStats -> Route.Route
failures library =
    Route.MediaFiles
        { filter = { text = "", libraryId = Maybe.map .libraryId library, probeFailed = Just True }
        , page = 1
        }



-- LIBRARIES


libraryTable : Preferences -> List LibraryStats -> Html msg
libraryTable preferences libraries =
    card "mt-4 overflow-hidden"
        [ table [ class "min-w-full divide-y divide-gray-200 text-left text-sm" ]
            [ thead []
                [ tr []
                    [ heading "pl-6" "Library"
                    , heading "text-right" "Files"
                    , heading "text-right" "Size"
                    , heading "text-right" "Running time"
                    , heading "text-right" "Probe failures"
                    , heading "pr-6" "Last scan"
                    ]
                ]
            , Html.Keyed.node "tbody"
                [ class "divide-y divide-gray-100" ]
                (List.map (\library -> ( Library.idToString library.libraryId, libraryRow preferences library )) libraries)
            ]
        ]


heading : String -> String -> Html msg
heading classes name =
    th [ attribute "scope" "col", class "px-3 py-3 font-semibold whitespace-nowrap text-gray-900", class classes ] [ text name ]


libraryRow : Preferences -> LibraryStats -> Html msg
libraryRow preferences library =
    let
        number =
            td [ class "px-3 py-3 text-right whitespace-nowrap text-gray-700 tabular-nums" ]
    in
    tr []
        [ td [ class "py-3 pr-3 pl-6 align-top" ]
            [ div [ class "flex items-center gap-x-2" ]
                [ a
                    [ Route.href (Route.MediaFiles { filter = { text = "", libraryId = Just library.libraryId, probeFailed = Nothing }, page = 1 })
                    , class "font-medium text-gray-900 hover:text-indigo-600 hover:underline"
                    ]
                    [ text library.name ]
                , if library.isEnabled then
                    text ""

                  else
                    Badge.view Badge.Gray "Disabled"
                ]
            ]
        , number [ text (Format.count preferences library.totals.files) ]
        , number [ text (Format.size preferences library.totals.sizeBytes) ]
        , number [ text (Format.runningTime preferences library.totals.durationMs) ]
        , number
            [ if library.totals.probeFailures > 0 then
                a [ Route.href (failures (Just library)), class "font-medium text-red-700 hover:text-red-600" ]
                    [ text (Format.count preferences library.totals.probeFailures) ]

              else
                text "0"
            ]
        , td [ class "py-3 pr-6 pl-3 text-gray-700" ] [ lastScan preferences library ]
        ]


lastScan : Preferences -> LibraryStats -> Html msg
lastScan preferences library =
    case library.lastScan of
        Nothing ->
            span [ class "text-gray-500" ] [ text "Never scanned" ]

        Just scan ->
            div []
                [ div [ class "flex items-center gap-x-2 whitespace-nowrap" ]
                    [ case scan.status of
                        Scan.LibraryFailed ->
                            Badge.view Badge.Red "Failed"

                        Scan.LibraryCancelled ->
                            Badge.view Badge.Gray "Cancelled"

                        _ ->
                            Badge.view Badge.Green "Completed"
                    , Format.dateTime preferences scan.finishedAt
                    ]
                , case scan.error of
                    Just error ->
                        p [ class "mt-1 text-sm text-red-700" ] [ text ("Couldn't scan " ++ library.name ++ ": " ++ error) ]

                    Nothing ->
                        text ""
                ]



-- AUDITS


audits : Preferences -> Dashboard.AuditsSummary -> Html msg
audits preferences summary =
    case ( summary.files, summary.lastRun ) of
        ( Just files, Just run ) ->
            div []
                [ p [ class "mt-1 text-sm text-gray-500" ]
                    [ text "Files that break an audit, each under the most severe one it breaks, as of the last run, "
                    , Format.dateTime preferences (Maybe.withDefault run.startedAt run.finishedAt)
                    , text "."
                    , if summary.isOutdated then
                        span [ class "text-yellow-800" ] [ text " Files have changed since: run the audits again to check them." ]

                      else
                        text ""
                    ]
                , dl [ class "mt-4 grid grid-cols-4 gap-4" ]
                    [ severityTile preferences Badge.Red "Errors" files.error
                    , severityTile preferences Badge.Yellow "Warnings" files.warning
                    , severityTile preferences Badge.Gray "Info" files.info
                    , card "flex items-center justify-center px-5 py-4"
                        [ a [ Route.href Route.Audits, class "text-sm font-semibold text-indigo-600 hover:text-indigo-500" ]
                            [ text "See the audits →" ]
                        ]
                    ]
                ]

        _ ->
            p [ class "mt-1 text-sm text-gray-500" ]
                [ text "The audits haven't run yet. "
                , a [ Route.href Route.Audits, class "font-semibold text-indigo-600 hover:text-indigo-500" ] [ text "Run them from the Audits page" ]
                , text " to check your files."
                ]


{-| A severity's label beside its count: the color is never alone.
-}
severityTile : Preferences -> Badge.Color -> String -> Int -> Html msg
severityTile preferences color label files =
    card "px-5 py-4"
        [ dt [] [ Badge.view color label ]
        , dd [ class "mt-2 flex items-baseline gap-x-1.5" ]
            [ span [ class "text-2xl font-semibold tracking-tight text-gray-900" ] [ text (Format.count preferences files) ]
            , span [ class "text-sm text-gray-500" ]
                [ text
                    (if files == 1 then
                        "file"

                     else
                        "files"
                    )
                ]
            ]
        ]



-- BREAKDOWNS


sum : List Count -> Int
sum =
    List.foldl (\count total -> total + count.files) 0


{-| Lists of counts side by side, each count's bar its share of `whole`: the
files with a main video track, or a main audio one. `kind` ("audio") is for
saying when a list is empty.
-}
breakdowns : Preferences -> String -> Int -> List ( String, List Count ) -> Html msg
breakdowns preferences kind whole lists =
    if whole == 0 then
        p [ class "mt-1 text-sm text-gray-500" ] [ text "No probed files have any yet." ]

    else
        div [ class "mt-4 grid grid-cols-3 gap-4" ]
            (List.map (breakdown preferences kind whole) lists)


breakdown : Preferences -> String -> Int -> ( String, List Count ) -> Html msg
breakdown preferences kind whole ( name, counts ) =
    card "px-5 py-4"
        [ h3 [ class "text-sm font-medium text-gray-500" ] [ text name ]
        , if List.isEmpty counts then
            p [ class "mt-3 text-sm text-gray-500" ] [ text ("No files have " ++ String.toLower name ++ " " ++ String.toLower kind ++ ".") ]

          else
            ul [ attribute "role" "list", class "mt-3 space-y-3" ] (List.map (meter preferences whole) counts)
        ]


{-| A label and its figures, over a thin bar of its share.
-}
meter : Preferences -> Int -> Count -> Html msg
meter preferences whole count =
    let
        { percent, fraction } =
            share count.files whole

        files =
            Format.count preferences count.files
    in
    li [ title (count.label ++ ": " ++ files ++ " files, " ++ percent) ]
        [ div [ class "flex items-baseline justify-between gap-x-3 text-sm" ]
            [ span [ class "truncate text-gray-900" ] [ text count.label ]
            , span [ class "whitespace-nowrap text-gray-700 tabular-nums" ]
                [ text files
                , span [ class "ml-2 inline-block w-10 text-right text-gray-500" ] [ text percent ]
                ]
            ]
        , div
            [ attribute "aria-hidden" "true"
            , class "mt-1.5 h-2 overflow-hidden rounded-full bg-indigo-100"
            ]
            [ div
                [ class "h-full rounded-full bg-indigo-600"
                , style "width" (String.fromFloat (fraction * 100) ++ "%")
                ]
                []
            ]
        ]



-- RECENTLY PROBED


recentlyProbed : Preferences -> List MediaFile.Summary -> Html msg
recentlyProbed preferences files =
    if List.isEmpty files then
        p [ class "mt-1 text-sm text-gray-500" ] [ text "No files have been probed yet. Scan a library to find them." ]

    else
        div []
            [ card "mt-4"
                [ -- Keyed by file, so that a file probed since doesn't take over
                  -- the rows (and the focus) of the ones after it.
                  Html.Keyed.ul [ attribute "role" "list", class "divide-y divide-gray-100" ]
                    (List.map (\file -> ( MediaFile.idToString file.id, recentFile preferences file )) files)
                ]
            , a [ Route.href Route.mediaFiles, class "mt-3 inline-block text-sm font-semibold text-indigo-600 hover:text-indigo-500" ]
                [ text "See all media files →" ]
            ]


recentFile : Preferences -> MediaFile.Summary -> Html msg
recentFile preferences file =
    li [ class "grid grid-cols-[minmax(0,1fr)_18rem_auto] items-center gap-x-6 px-6 py-3" ]
        [ div [ class "min-w-0" ]
            [ a
                [ Route.href (Route.MediaFile file.id)
                , class "block truncate text-sm font-medium text-gray-900 hover:text-indigo-600 hover:underline"
                ]
                [ text file.displayName ]
            , p [ class "mt-0.5 truncate text-xs text-gray-500" ] [ text file.libraryName ]
            ]
        , div [ class "min-w-0 text-sm text-gray-700" ] (Ui.MediaFile.formats file)
        , div [ class "text-right text-xs whitespace-nowrap text-gray-500" ] [ Format.dateTime preferences file.probedAt ]
        ]
