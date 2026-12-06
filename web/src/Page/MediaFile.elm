module Page.MediaFile exposing
    ( Model, Msg(..), init, subscriptions, update, view
    , Report(..)
    )

{-| One media file: what it is, every track its probe found, the audits it
breaks, and ffprobe's own report, which is fetched only when it's opened.

When a scan finishes part of its work, the file may have been probed again or
removed, and when a run of the audits completes, its findings may have
changed: the page fetches what it shows again.

@docs Model, Msg, init, subscriptions, update, view
@docs Report

-}

import Api
import Api.Audit as Audit
import Api.Event as Event
import Api.MediaFile as MediaFile exposing (AudioTrack, Disposition, MediaFile, Probe, SubtitleTrack, VideoTrack)
import Api.Preferences exposing (Preferences)
import EventStream
import Format
import Html exposing (Html, a, button, dd, div, dl, dt, h2, li, node, p, pre, span, table, tbody, td, text, th, thead, tr, ul)
import Html.Attributes exposing (attribute, class, href, id, rel, target)
import Html.Events exposing (onClick)
import Remote exposing (Remote(..))
import Route
import Ui.Audit
import Ui.Badge as Badge
import Ui.Button as Button
import Ui.Icon as Icon
import Ui.MediaFile
import Ui.Page



-- MODEL


type alias Model =
    { id : MediaFile.Id
    , file : Remote MediaFile

    -- The last completed run of the audits, which the findings are from.
    -- Without it, the findings are still shown, without saying when.
    , lastRun : Maybe (Maybe Audit.Run)
    , report : Report

    -- Count the requests for each. A response is taken only if it answers
    -- the latest, so an older one can't undo a newer one.
    , fileRequest : Int
    , overviewRequest : Int
    , reportRequest : Int
    }


{-| ffprobe's report, which is long: closed until it's asked for.
-}
type Report
    = Closed
    | Open (Remote String)


init : MediaFile.Id -> ( Model, Cmd Msg )
init id =
    fetch
        { id = id
        , file = Loading
        , lastRun = Nothing
        , report = Closed
        , fileRequest = 0
        , overviewRequest = 0
        , reportRequest = 0
        }


isReportOpen : Model -> Bool
isReportOpen model =
    model.report /= Closed


{-| Asks for everything shown, superseding any request still on its way.
What's shown stays until the answers arrive.
-}
fetch : Model -> ( Model, Cmd Msg )
fetch model =
    let
        fileRequest =
            model.fileRequest + 1

        overviewRequest =
            model.overviewRequest + 1

        ( withReport, reportCmd ) =
            if isReportOpen model then
                fetchReport model

            else
                ( model, Cmd.none )
    in
    ( { withReport | fileRequest = fileRequest, overviewRequest = overviewRequest }
    , Cmd.batch
        [ MediaFile.get model.id (GotFile fileRequest)
        , Audit.overview (GotOverview overviewRequest)
        , reportCmd
        ]
    )


fetchReport : Model -> ( Model, Cmd Msg )
fetchReport model =
    let
        number =
            model.reportRequest + 1
    in
    ( { model | reportRequest = number }, MediaFile.report model.id (GotReport number) )


subscriptions : Sub Msg
subscriptions =
    EventStream.listen StreamUpdated



-- UPDATE


type Msg
    = GotFile Int (Result Api.Error MediaFile)
    | GotOverview Int (Result Api.Error Audit.Overview)
    | GotReport Int (Result Api.Error String)
    | ReloadClicked
    | ReportToggled
    | ReportReloadClicked
    | StreamUpdated EventStream.Message


update : Msg -> Model -> ( Model, Cmd Msg )
update msg model =
    case msg of
        GotFile number result ->
            if number == model.fileRequest then
                ( { model | file = Remote.fromResult result }, Cmd.none )

            else
                ( model, Cmd.none )

        GotOverview number result ->
            if number == model.overviewRequest then
                case result of
                    Ok overview ->
                        ( { model | lastRun = Just overview.lastRun }, Cmd.none )

                    Err _ ->
                        -- The findings are shown without saying when they're
                        -- from, rather than with a run they may not be from.
                        ( { model | lastRun = Nothing }, Cmd.none )

            else
                ( model, Cmd.none )

        GotReport number result ->
            if number == model.reportRequest && isReportOpen model then
                ( { model | report = Open (Remote.fromResult result) }, Cmd.none )

            else
                ( model, Cmd.none )

        ReloadClicked ->
            fetch { model | file = Loading }

        ReportToggled ->
            case model.report of
                Closed ->
                    fetchReport { model | report = Open Loading }

                Open _ ->
                    ( { model | report = Closed }, Cmd.none )

        ReportReloadClicked ->
            fetchReport { model | report = Open Loading }

        StreamUpdated (EventStream.Received event) ->
            case event of
                Event.LibraryScanFinished ->
                    fetch model

                Event.ScanFinished _ ->
                    fetch model

                Event.AuditRunFinished _ Audit.Completed ->
                    fetch model

                Event.Resync ->
                    fetch model

                _ ->
                    ( model, Cmd.none )

        StreamUpdated EventStream.Opened ->
            -- Whatever happened while the stream was closed was missed.
            fetch model

        StreamUpdated EventStream.Lost ->
            ( model, Cmd.none )



-- VIEW


{-| The page's title, for the browser's tab, and its content.
-}
view : Preferences -> Model -> ( String, Html Msg )
view preferences model =
    case model.file of
        Loading ->
            ( "Media file", div [] [ backLink, p [ class "mt-6 text-sm text-gray-500" ] [ text "Loading the file…" ] ] )

        Failed error ->
            ( "Media file"
            , div []
                [ backLink
                , div [ class "mt-6" ]
                    [ if isNotFound error then
                        Ui.Page.header
                            { title = "File not found"
                            , description = Just "There's no media file at this address. A scan removes the files it no longer finds."
                            , actions = []
                            }

                      else
                        Ui.Page.errorBanner ("Couldn't load the file: " ++ Api.describeError error)
                            [ Button.view Button.Secondary [ onClick ReloadClicked ] "Try again" ]
                    ]
                ]
            )

        Loaded file ->
            ( file.summary.displayName
            , div []
                [ backLink
                , div [ class "mt-6" ]
                    [ Ui.Page.header { title = file.summary.displayName, description = Nothing, actions = [] }
                    , p [ class "mt-2 font-mono text-sm break-all text-gray-500" ] [ text file.summary.path ]
                    ]
                , case file.summary.probeError of
                    Just error ->
                        div [ attribute "role" "alert", class "mt-6 rounded-md bg-red-50 p-4 text-sm text-red-800" ]
                            [ p [ class "font-medium" ] [ text "ffprobe couldn't read this file" ]
                            , p [ class "mt-1" ] [ text error ]
                            , p [ class "mt-1" ] [ text "It's probed again on every scan, until it works." ]
                            ]

                    Nothing ->
                        text ""
                , viewSummary preferences file
                , viewFindings preferences model file
                , case file.probe of
                    Just probe ->
                        div []
                            [ viewVideo preferences probe.video
                            , viewAudio preferences probe.audio
                            , viewSubtitles probe.subtitles
                            , viewReport preferences model probe
                            ]

                    Nothing ->
                        text ""
                ]
            )


backLink : Html msg
backLink =
    a [ Route.href Route.mediaFiles, class "inline-flex items-center gap-x-1 text-sm font-medium text-gray-500 hover:text-gray-700" ]
        [ Icon.view "size-4" Icon.back, text "Media files" ]


section : String -> List (Html msg) -> Html msg
section title content =
    div [ class "mt-10" ]
        (h2 [ class "text-base/7 font-semibold text-gray-900" ] [ text title ] :: content)


card : List (Html.Attribute msg) -> List (Html msg) -> Html msg
card attributes =
    div (class "mt-4 rounded-lg bg-white shadow-xs ring-1 ring-gray-900/5" :: attributes)


viewSummary : Preferences -> MediaFile -> Html msg
viewSummary preferences file =
    let
        summary =
            file.summary

        probed =
            file.probe
    in
    card [ class "px-6 py-5" ]
        [ dl [ class "grid grid-cols-4 gap-x-6 gap-y-5" ]
            (List.filterMap identity
                [ Just
                    ( "Library"
                    , a
                        [ Route.href (Route.MediaFiles { filter = { text = "", libraryId = Just summary.libraryId, probeFailed = Nothing }, page = 1 })
                        , class "text-indigo-600 hover:text-indigo-500"
                        ]
                        [ text summary.libraryName ]
                    )
                , Just ( "Size", text (Format.size preferences summary.sizeBytes) )
                , Maybe.map (\ms -> ( "Duration", text (Format.duration ms) )) summary.durationMs
                , Maybe.map (\probe -> ( "Container", text probe.container.label )) probed
                , Maybe.map (\video -> ( "Video", text (Ui.MediaFile.videoSummary video) )) summary.video
                , Maybe.map (\audio -> ( "Main audio", text (Ui.MediaFile.audioSummary audio) )) summary.audio
                , probed
                    |> Maybe.andThen .bitRateBps
                    |> Maybe.map (\bps -> ( "Overall bit rate", text (Format.bitRate preferences bps) ))
                , Just ( "Modified", Format.dateTime preferences file.modifiedAt )
                , Just ( "First found", Format.dateTime preferences file.createdAt )
                , Just ( "Last probed", Format.dateTime preferences summary.probedAt )
                ]
                |> List.map
                    (\( name, value ) ->
                        div [ class "min-w-0" ]
                            [ dt [ class "text-sm text-gray-500" ] [ text name ]
                            , dd [ class "mt-1 text-sm font-medium break-words text-gray-900" ] [ value ]
                            ]
                    )
            )
        ]


viewFindings : Preferences -> Model -> MediaFile -> Html msg
viewFindings preferences model file =
    let
        asOf =
            case model.lastRun of
                Just (Just run) ->
                    p [ class "mt-1 text-sm text-gray-500" ]
                        [ text "As of the audits' last run, "
                        , Format.dateTime preferences (Maybe.withDefault run.startedAt run.finishedAt)
                        , text "."
                        ]

                _ ->
                    text ""
    in
    section "Audits"
        (case file.findings of
            [] ->
                if file.summary.probeError /= Nothing then
                    [ p [ class "mt-1 text-sm text-gray-500" ] [ text "The audits check what a probe found, so they can't check this file until it's probed." ] ]

                else if model.lastRun == Just Nothing then
                    [ p [ class "mt-1 text-sm text-gray-500" ] [ text "The audits haven't run yet. Run them from the Audits page to check your files." ] ]

                else
                    [ asOf, p [ class "mt-4 text-sm text-gray-700" ] [ text "This file breaks none of the audits." ] ]

            findings ->
                [ asOf, findingList findings ]
        )


findingList : List MediaFile.Finding -> Html msg
findingList findings =
    card []
        [ ul [ attribute "role" "list", class "divide-y divide-gray-100" ]
            (List.map
                (\finding ->
                    li [ class "flex items-center gap-x-3 px-6 py-3" ]
                        [ Ui.Audit.severity finding.severity
                        , a
                            [ Route.href (Route.Audit { slug = finding.slug, page = 1 })
                            , class "text-sm font-medium text-gray-900 hover:text-indigo-600 hover:underline"
                            ]
                            [ text finding.name ]
                        ]
                )
                findings
            )
        ]



-- TRACKS


viewVideo : Preferences -> List VideoTrack -> Html msg
viewVideo preferences tracks =
    section ("Video" ++ trackCount tracks)
        (if List.isEmpty tracks then
            [ none "No video tracks." ]

         else
            List.map (viewVideoTrack preferences) tracks
        )


viewVideoTrack : Preferences -> VideoTrack -> Html msg
viewVideoTrack preferences track =
    card [ class "px-6 py-5" ]
        [ div [ class "flex flex-wrap items-center gap-x-3 gap-y-2" ]
            (span [ class "text-sm font-semibold text-gray-900" ]
                [ text (String.join " · " (List.filterMap identity [ Just track.codec.label, track.profile ])) ]
                :: trackNumber track.index
                :: flags track.disposition
            )
        , dl [ class "mt-4 grid grid-cols-4 gap-x-6 gap-y-4" ]
            (List.map term
                (List.filterMap identity
                    [ Just ( "Resolution", String.fromInt track.width ++ " × " ++ String.fromInt track.height ++ " (" ++ track.resolution.label ++ ")" )
                    , Just ( "HDR", track.hdr.label )
                    , Maybe.map (\dv -> ( "Dolby Vision", dolbyVision dv )) track.dolbyVision
                    , Maybe.map (\depth -> ( "Bit depth", String.fromInt depth ++ "-bit" )) track.bitDepth
                    , Maybe.map (\fps -> ( "Frame rate", Format.frameRate preferences fps )) track.frameRate
                    , Maybe.map (\bps -> ( "Bit rate", Format.bitRate preferences bps )) track.bitRateBps
                    , Maybe.map (\format -> ( "Pixel format", format )) track.pixelFormat
                    , Maybe.map (\primaries -> ( "Color primaries", primaries )) track.colorPrimaries
                    , Maybe.map (\space -> ( "Color space", space )) track.colorSpace
                    , Maybe.map (\transfer -> ( "Color transfer", transfer )) track.colorTransfer
                    , Maybe.map (\language -> ( "Language", language )) track.language
                    , Maybe.map (\name -> ( "Title", name )) track.title
                    ]
                )
            )
        ]


{-| "Profile 8, level 6 · compatibility 1 · RPU, base layer"
-}
dolbyVision : MediaFile.DolbyVision -> String
dolbyVision dv =
    let
        layers =
            [ ( dv.hasRpu, "RPU" ), ( dv.hasBaseLayer, "base layer" ), ( dv.hasEnhancementLayer, "enhancement layer" ) ]
                |> List.filterMap
                    (\( has, name ) ->
                        if has == Just True then
                            Just name

                        else
                            Nothing
                    )
    in
    [ Just ("Profile " ++ String.fromInt dv.profile ++ ", level " ++ String.fromInt dv.level)
    , Maybe.map (\compatibility -> "compatibility " ++ String.fromInt compatibility) dv.compatibilityId
    , if List.isEmpty layers then
        Nothing

      else
        Just (String.join ", " layers)
    ]
        |> List.filterMap identity
        |> String.join " · "


term : ( String, String ) -> Html msg
term ( name, value ) =
    div [ class "min-w-0" ]
        [ dt [ class "text-sm text-gray-500" ] [ text name ]
        , dd [ class "mt-1 text-sm break-words text-gray-900" ] [ text value ]
        ]


viewAudio : Preferences -> List AudioTrack -> Html msg
viewAudio preferences tracks =
    section ("Audio" ++ trackCount tracks)
        (if List.isEmpty tracks then
            [ none "No audio tracks." ]

         else
            [ trackTable [ "#", "Format", "Layout", "Codec", "Sample rate", "Bit rate", "Language", "Title", "Flags" ]
                (List.map (viewAudioTrack preferences) tracks)
            ]
        )


viewAudioTrack : Preferences -> AudioTrack -> List (Html msg)
viewAudioTrack preferences track =
    [ text (String.fromInt track.index)
    , div [ class "flex flex-wrap items-center gap-1.5" ]
        (span [ class "font-medium text-gray-900" ] [ text track.format.label ]
            :: List.filterMap identity
                [ Maybe.map (\immersive -> Badge.view Badge.Indigo immersive.label) track.immersive
                , if track.isLossless then
                    Just (Badge.view Badge.Green "Lossless")

                  else
                    Nothing
                ]
        )
    , div []
        [ text track.layout.label
        , case ( track.channelLayout, track.channels ) of
            ( Just layout, Just channels ) ->
                quiet (layout ++ ", " ++ String.fromInt channels ++ " ch")

            ( Nothing, Just channels ) ->
                quiet (String.fromInt channels ++ " ch")

            ( Just layout, Nothing ) ->
                quiet layout

            ( Nothing, Nothing ) ->
                text ""
        ]
    , wrapping
        (div []
            [ span [ class "font-mono text-xs" ] [ text track.codec ]
            , Maybe.map quiet track.profile |> Maybe.withDefault (text "")
            ]
        )
    , optional (Format.sampleRate preferences) track.sampleRateHz
    , optional (Format.bitRate preferences) track.bitRateBps
    , optional identity track.language
    , wrapping (optional identity track.title)
    , div [ class "flex gap-1" ] (flags track.disposition)
    ]


viewSubtitles : List SubtitleTrack -> Html msg
viewSubtitles tracks =
    section ("Subtitles" ++ trackCount tracks)
        (if List.isEmpty tracks then
            [ none "No subtitle tracks." ]

         else
            [ trackTable [ "#", "Format", "Language", "Title", "Flags" ]
                (List.map
                    (\track ->
                        [ text (String.fromInt track.index)
                        , span [ class "font-medium text-gray-900" ] [ text track.codec.label ]
                        , optional identity track.language
                        , wrapping (optional identity track.title)
                        , div [ class "flex gap-1" ] (flags track.disposition)
                        ]
                    )
                    tracks
                )
            ]
        )


trackTable : List String -> List (List (Html msg)) -> Html msg
trackTable headings rows =
    card [ class "overflow-x-auto" ]
        [ table [ class "min-w-full divide-y divide-gray-200 text-left text-sm" ]
            [ thead []
                [ tr []
                    (List.map
                        (\heading -> th [ attribute "scope" "col", class "px-4 py-3 font-semibold whitespace-nowrap text-gray-900 first:pl-6" ] [ text heading ])
                        headings
                    )
                ]
            , tbody [ class "divide-y divide-gray-100" ]
                (List.map
                    (\cells -> tr [] (List.map (\cell -> td [ class "px-4 py-3 align-top whitespace-nowrap text-gray-700 first:pl-6 first:text-gray-500" ] [ cell ]) cells))
                    rows
                )
            ]
        ]


{-| The track's index among all the file's streams, as ffprobe numbers them.
-}
trackNumber : Int -> Html msg
trackNumber index =
    span [ class "text-sm text-gray-500" ] [ text ("Stream " ++ String.fromInt index) ]


trackCount : List a -> String
trackCount tracks =
    case List.length tracks of
        0 ->
            ""

        n ->
            " (" ++ String.fromInt n ++ ")"


{-| The flags the muxer set on a track, as badges.
-}
flags : Disposition -> List (Html msg)
flags disposition =
    [ ( disposition.default, "Default" )
    , ( disposition.forced, "Forced" )
    , ( disposition.original, "Original" )
    , ( disposition.dub, "Dub" )
    , ( disposition.hearingImpaired, "Hearing impaired" )
    , ( disposition.visualImpaired, "Visual impaired" )
    , ( disposition.captions, "Captions" )
    ]
        |> List.filter Tuple.first
        |> List.map (\( _, label ) -> Badge.view Badge.Gray label)


optional : (a -> String) -> Maybe a -> Html msg
optional toString value =
    case value of
        Just present ->
            text (toString present)

        Nothing ->
            span [ class "text-gray-400" ] [ text "—" ]


{-| A cell's content that may wrap: titles and profiles can be long.
-}
wrapping : Html msg -> Html msg
wrapping content =
    div [ class "min-w-32 whitespace-normal" ] [ content ]


quiet : String -> Html msg
quiet content =
    span [ class "block text-xs text-gray-500" ] [ text content ]


none : String -> Html msg
none message =
    p [ class "mt-2 text-sm text-gray-500" ] [ text message ]



-- REPORT


viewReport : Preferences -> Model -> Probe -> Html Msg
viewReport preferences model probe =
    let
        isOpen =
            isReportOpen model
    in
    section "ffprobe report"
        [ p [ class "mt-1 text-sm text-gray-500" ]
            [ text
                ("What ffprobe "
                    ++ probe.ffprobeVersion
                    ++ " wrote about the file, read in "
                    ++ Format.count preferences probe.tookMs
                    ++ " ms. Everything above was derived from it."
                )
            ]
        , div [ class "mt-4 flex items-center gap-x-4" ]
            [ button
                [ Html.Attributes.type_ "button"
                , onClick ReportToggled
                , attribute "aria-expanded"
                    (if isOpen then
                        "true"

                     else
                        "false"
                    )
                , attribute "aria-controls" reportId
                , class "inline-flex cursor-pointer items-center gap-x-1.5 rounded-md bg-white px-3 py-2 text-sm font-semibold text-gray-900 shadow-xs ring-1 ring-gray-300 ring-inset hover:bg-gray-50"
                ]
                [ Icon.view
                    (if isOpen then
                        "size-4 rotate-90"

                     else
                        "size-4"
                    )
                    Icon.forward
                , text
                    (if isOpen then
                        "Hide the report"

                     else
                        "Show the report"
                    )
                ]
            , case model.report of
                Open (Loaded _) ->
                    copyButton

                _ ->
                    text ""
            , a
                [ href (MediaFile.reportUrl model.id)
                , target "_blank"
                , rel "noopener"
                , class "text-sm font-semibold text-indigo-600 hover:text-indigo-500"
                ]
                [ text "Open as JSON" ]
            ]
        , case model.report of
            Closed ->
                text ""

            Open Loading ->
                p [ id reportId, class "mt-4 text-sm text-gray-500" ] [ text "Loading the report…" ]

            Open (Failed error) ->
                div [ id reportId, class "mt-4" ]
                    [ Ui.Page.errorBanner ("Couldn't load the report: " ++ Api.describeError error)
                        [ Button.view Button.Secondary [ onClick ReportReloadClicked ] "Try again" ]
                    ]

            Open (Loaded report) ->
                pre
                    [ id reportId
                    , attribute "tabindex" "0"
                    , class "mt-4 max-h-[36rem] overflow-auto rounded-lg bg-gray-50 p-4 font-mono text-xs/5 text-gray-800 ring-1 ring-gray-900/5"
                    ]
                    [ text report ]
        ]


reportId : String
reportId =
    "ffprobe-report"


{-| Copies the report: `<lux-copy>` (in `main.js`) does the copying, and marks
itself `data-copied` or `data-failed` for a moment after, which the labels
follow.
-}
copyButton : Html msg
copyButton =
    node "lux-copy"
        [ attribute "for" reportId, class "group" ]
        [ button
            [ Html.Attributes.type_ "button"
            , class "cursor-pointer text-sm font-semibold text-indigo-600 hover:text-indigo-500"
            ]
            [ span [ class "group-data-copied:hidden group-data-failed:hidden" ] [ text "Copy" ]
            , span [ attribute "role" "status", class "hidden group-data-copied:inline" ] [ text "Copied" ]
            , span [ attribute "role" "status", class "hidden text-red-600 group-data-failed:inline" ] [ text "Couldn't copy" ]
            ]
        ]


isNotFound : Api.Error -> Bool
isNotFound error =
    case error of
        Api.Rejected { code } ->
            -- An id that isn't one is as unknown as one that isn't there.
            code == "media_file_not_found" || code == "invalid_request"

        _ ->
            False
