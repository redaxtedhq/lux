module Api.MediaFile exposing
    ( Id, idToString, idFromUrl, idDecoder
    , Summary, VideoSummary, AudioSummary, summaryDecoder
    , MediaFile, Probe, VideoTrack, DolbyVision, AudioTrack, SubtitleTrack, Disposition, Finding, decoder
    , Filter, noFilter, list, get, report, reportUrl
    )

{-| Media files: what the scans found under the libraries, and what their
probes say. Every derived value comes with its label (see `Api.Labeled`).

@docs Id, idToString, idFromUrl, idDecoder
@docs Summary, VideoSummary, AudioSummary, summaryDecoder
@docs MediaFile, Probe, VideoTrack, DolbyVision, AudioTrack, SubtitleTrack, Disposition, Finding, decoder


# Requests

@docs Filter, noFilter, list, get, report, reportUrl

-}

import Api exposing (Labeled)
import Api.Library as Library
import Api.Severity as Severity exposing (Severity)
import Iso8601
import Json.Decode as Decode exposing (Decoder)
import Time
import Url.Builder


{-| From the server, or from a URL the server gave a link to (see
`idFromUrl`).
-}
type Id
    = Id String


idToString : Id -> String
idToString (Id id) =
    id


{-| An id from the address bar. It may have been typed or mangled, but the
server checks every id it's sent, and answers about one it doesn't know.
-}
idFromUrl : String -> Id
idFromUrl =
    Id


idDecoder : Decoder Id
idDecoder =
    Decode.map Id Decode.string


{-| A file in a list.
-}
type alias Summary =
    { id : Id
    , libraryId : Library.Id
    , libraryName : String

    -- The file name, and the same without its extension.
    , name : String
    , displayName : String
    , path : String
    , sizeBytes : Int
    , durationMs : Maybe Int

    -- When it was last probed, whether or not that worked.
    , probedAt : Time.Posix

    -- Why its last probe failed.
    , probeError : Maybe String

    -- Its first video track.
    , video : Maybe VideoSummary

    -- Its first default audio track, or its first if none is default.
    , audio : Maybe AudioSummary
    }


type alias VideoSummary =
    { codec : Labeled
    , width : Int
    , height : Int
    , resolution : Labeled
    , hdr : Labeled
    }


type alias AudioSummary =
    { format : Labeled
    , immersive : Maybe Labeled
    , layout : Labeled

    -- The tag the file carries ("eng").
    , language : Maybe String
    }


{-| One file, with everything its probe found.
-}
type alias MediaFile =
    { summary : Summary
    , modifiedAt : Time.Posix
    , createdAt : Time.Posix
    , updatedAt : Time.Posix

    -- `Nothing` if its last probe failed.
    , probe : Maybe Probe

    -- The audits it breaks, as of the last completed run, in the audits'
    -- order.
    , findings : List Finding
    }


type alias Probe =
    { ffprobeVersion : String
    , parserVersion : Int
    , tookMs : Int
    , container : Labeled
    , durationMs : Maybe Int
    , bitRateBps : Maybe Int
    , video : List VideoTrack
    , audio : List AudioTrack
    , subtitles : List SubtitleTrack
    }


type alias VideoTrack =
    { index : Int
    , codec : Labeled
    , profile : Maybe String
    , width : Int
    , height : Int
    , resolution : Labeled
    , bitDepth : Maybe Int
    , frameRate : Maybe Float
    , bitRateBps : Maybe Int
    , pixelFormat : Maybe String
    , colorPrimaries : Maybe String
    , colorSpace : Maybe String
    , colorTransfer : Maybe String
    , hdr : Labeled
    , dolbyVision : Maybe DolbyVision
    , language : Maybe String
    , title : Maybe String
    , disposition : Disposition
    }


type alias DolbyVision =
    { profile : Int
    , level : Int
    , compatibilityId : Maybe Int
    , hasRpu : Maybe Bool
    , hasEnhancementLayer : Maybe Bool
    , hasBaseLayer : Maybe Bool
    }


type alias AudioTrack =
    { index : Int

    -- ffprobe's codec name; `format` is what's derived from it.
    , codec : String
    , profile : Maybe String
    , format : Labeled
    , immersive : Maybe Labeled
    , isLossless : Bool
    , channels : Maybe Int

    -- ffprobe's layout name ("5.1(side)"); `layout` is what's derived.
    , channelLayout : Maybe String
    , layout : Labeled
    , sampleRateHz : Maybe Int
    , bitRateBps : Maybe Int
    , language : Maybe String
    , title : Maybe String
    , disposition : Disposition
    }


type alias SubtitleTrack =
    { index : Int
    , codec : Labeled
    , language : Maybe String
    , title : Maybe String
    , disposition : Disposition
    }


{-| Flags the muxer set on a track.
-}
type alias Disposition =
    { default : Bool
    , forced : Bool
    , hearingImpaired : Bool
    , visualImpaired : Bool
    , captions : Bool
    , dub : Bool
    , original : Bool
    }


{-| An audit the file breaks.
-}
type alias Finding =
    { slug : String
    , name : String
    , severity : Severity
    }



-- DECODERS


summaryDecoder : Decoder Summary
summaryDecoder =
    Decode.succeed Summary
        |> Api.with "id" idDecoder
        |> Api.with "libraryId" Library.idDecoder
        |> Api.with "libraryName" Decode.string
        |> Api.with "name" Decode.string
        |> Api.with "displayName" Decode.string
        |> Api.with "path" Decode.string
        |> Api.with "sizeBytes" Decode.int
        |> Api.with "durationMs" (Decode.nullable Decode.int)
        |> Api.with "probedAt" Iso8601.decoder
        |> Api.with "probeError" (Decode.nullable Decode.string)
        |> Api.with "video" (Decode.nullable videoSummaryDecoder)
        |> Api.with "audio" (Decode.nullable audioSummaryDecoder)


videoSummaryDecoder : Decoder VideoSummary
videoSummaryDecoder =
    Decode.map5 VideoSummary
        (Api.labeled "codec" "codecLabel")
        (Decode.field "width" Decode.int)
        (Decode.field "height" Decode.int)
        (Api.labeled "resolution" "resolutionLabel")
        (Api.labeled "hdrFormat" "hdrLabel")


audioSummaryDecoder : Decoder AudioSummary
audioSummaryDecoder =
    Decode.map4 AudioSummary
        (Api.labeled "format" "formatLabel")
        immersiveDecoder
        (Api.labeled "layout" "layoutLabel")
        (Decode.field "language" (Decode.nullable Decode.string))


decoder : Decoder MediaFile
decoder =
    Decode.map6 MediaFile
        summaryDecoder
        (Decode.field "modifiedAt" Iso8601.decoder)
        (Decode.field "createdAt" Iso8601.decoder)
        (Decode.field "updatedAt" Iso8601.decoder)
        (Decode.field "probe" (Decode.nullable probeDecoder))
        (Decode.field "findings" (Decode.list findingDecoder))


probeDecoder : Decoder Probe
probeDecoder =
    Decode.succeed Probe
        |> Api.with "ffprobeVersion" Decode.string
        |> Api.with "parserVersion" Decode.int
        |> Api.with "tookMs" Decode.int
        |> andLabeled "container" "containerLabel"
        |> Api.with "durationMs" (Decode.nullable Decode.int)
        |> Api.with "bitRateBps" (Decode.nullable Decode.int)
        |> Api.with "video" (Decode.list videoTrackDecoder)
        |> Api.with "audio" (Decode.list audioTrackDecoder)
        |> Api.with "subtitles" (Decode.list subtitleTrackDecoder)


videoTrackDecoder : Decoder VideoTrack
videoTrackDecoder =
    Decode.succeed VideoTrack
        |> Api.with "index" Decode.int
        |> andLabeled "codec" "codecLabel"
        |> Api.with "profile" (Decode.nullable Decode.string)
        |> Api.with "width" Decode.int
        |> Api.with "height" Decode.int
        |> andLabeled "resolution" "resolutionLabel"
        |> Api.with "bitDepth" (Decode.nullable Decode.int)
        |> Api.with "frameRate" (Decode.nullable Decode.float)
        |> Api.with "bitRateBps" (Decode.nullable Decode.int)
        |> Api.with "pixelFormat" (Decode.nullable Decode.string)
        |> Api.with "colorPrimaries" (Decode.nullable Decode.string)
        |> Api.with "colorSpace" (Decode.nullable Decode.string)
        |> Api.with "colorTransfer" (Decode.nullable Decode.string)
        |> andLabeled "hdrFormat" "hdrLabel"
        |> Api.with "dolbyVision" (Decode.nullable dolbyVisionDecoder)
        |> Api.with "language" (Decode.nullable Decode.string)
        |> Api.with "title" (Decode.nullable Decode.string)
        |> Api.with "disposition" dispositionDecoder


dolbyVisionDecoder : Decoder DolbyVision
dolbyVisionDecoder =
    Decode.map6 DolbyVision
        (Decode.field "profile" Decode.int)
        (Decode.field "level" Decode.int)
        (Decode.field "compatibilityId" (Decode.nullable Decode.int))
        (Decode.field "hasRpu" (Decode.nullable Decode.bool))
        (Decode.field "hasEnhancementLayer" (Decode.nullable Decode.bool))
        (Decode.field "hasBaseLayer" (Decode.nullable Decode.bool))


audioTrackDecoder : Decoder AudioTrack
audioTrackDecoder =
    Decode.succeed AudioTrack
        |> Api.with "index" Decode.int
        |> Api.with "codec" Decode.string
        |> Api.with "profile" (Decode.nullable Decode.string)
        |> andLabeled "format" "formatLabel"
        |> andMap immersiveDecoder
        |> Api.with "isLossless" Decode.bool
        |> Api.with "channels" (Decode.nullable Decode.int)
        |> Api.with "channelLayout" (Decode.nullable Decode.string)
        |> andLabeled "layout" "layoutLabel"
        |> Api.with "sampleRateHz" (Decode.nullable Decode.int)
        |> Api.with "bitRateBps" (Decode.nullable Decode.int)
        |> Api.with "language" (Decode.nullable Decode.string)
        |> Api.with "title" (Decode.nullable Decode.string)
        |> Api.with "disposition" dispositionDecoder


subtitleTrackDecoder : Decoder SubtitleTrack
subtitleTrackDecoder =
    Decode.map5 SubtitleTrack
        (Decode.field "index" Decode.int)
        (Api.labeled "codec" "codecLabel")
        (Decode.field "language" (Decode.nullable Decode.string))
        (Decode.field "title" (Decode.nullable Decode.string))
        (Decode.field "disposition" dispositionDecoder)


dispositionDecoder : Decoder Disposition
dispositionDecoder =
    Decode.map7 Disposition
        (Decode.field "default" Decode.bool)
        (Decode.field "forced" Decode.bool)
        (Decode.field "hearingImpaired" Decode.bool)
        (Decode.field "visualImpaired" Decode.bool)
        (Decode.field "captions" Decode.bool)
        (Decode.field "dub" Decode.bool)
        (Decode.field "original" Decode.bool)


findingDecoder : Decoder Finding
findingDecoder =
    Decode.map3 Finding
        (Decode.field "slug" Decode.string)
        (Decode.field "name" Decode.string)
        (Decode.field "severity" Severity.decoder)


{-| `immersive` and its label, both null when the track has none.
-}
immersiveDecoder : Decoder (Maybe Labeled)
immersiveDecoder =
    Decode.map2 (Maybe.map2 Labeled)
        (Decode.field "immersive" (Decode.nullable Decode.string))
        (Decode.field "immersiveLabel" (Decode.nullable Decode.string))


andLabeled : String -> String -> Decoder (Labeled -> b) -> Decoder b
andLabeled name labelName =
    andMap (Api.labeled name labelName)


andMap : Decoder a -> Decoder (a -> b) -> Decoder b
andMap =
    Decode.map2 (|>)



-- REQUESTS


{-| Which files to list. Blank `text` is no search; with some, the best
matches come first, and otherwise files are by name.
-}
type alias Filter =
    { text : String
    , libraryId : Maybe Library.Id

    -- `Just True` for only the files whose last probe failed, `Just False`
    -- for only the others.
    , probeFailed : Maybe Bool
    }


noFilter : Filter
noFilter =
    { text = "", libraryId = Nothing, probeFailed = Nothing }


{-| Page `page` (from 1) of the files the filter lets through, `pageSize` at a
time.
-}
list : Filter -> { page : Int, pageSize : Int } -> (Result Api.Error (Api.Page Summary) -> msg) -> Cmd msg
list filter { page, pageSize } toMsg =
    let
        query =
            List.filterMap identity
                [ if String.isEmpty (String.trim filter.text) then
                    Nothing

                  else
                    Just (Url.Builder.string "q" filter.text)
                , Maybe.map (Library.idToString >> Url.Builder.string "libraryId") filter.libraryId
                , Maybe.map (boolToString >> Url.Builder.string "probeFailed") filter.probeFailed
                , Just (Url.Builder.int "page" page)
                , Just (Url.Builder.int "pageSize" pageSize)
                ]
    in
    Api.get (Url.Builder.absolute [ "media-files" ] query)
        (Api.expectJson toMsg (Api.pageDecoder summaryDecoder))


get : Id -> (Result Api.Error MediaFile -> msg) -> Cmd msg
get id toMsg =
    Api.get (path id) (Api.expectJson toMsg decoder)


{-| The file's last probe's report, as ffprobe wrote it. A file whose last
probe failed has none: `probe_not_found`.
-}
report : Id -> (Result Api.Error String -> msg) -> Cmd msg
report id toMsg =
    Api.get (reportPath id) (Api.expectText toMsg)


path : Id -> String
path id =
    Url.Builder.absolute [ "media-files", idToString id ] []


{-| The report's address, to open it in the browser.
-}
reportUrl : Id -> String
reportUrl id =
    "/api" ++ reportPath id


reportPath : Id -> String
reportPath id =
    Url.Builder.absolute [ "media-files", idToString id, "ffprobe" ] []


boolToString : Bool -> String
boolToString bool =
    if bool then
        "true"

    else
        "false"
