module Ui.MediaFile exposing (videoSummary, audioSummary, formats)

{-| How a media file is shown wherever it's listed: its main video and audio
in a line each, from the labels the server derived.

@docs videoSummary, audioSummary, formats

-}

import Api.MediaFile exposing (AudioSummary, Summary, VideoSummary)
import Html exposing (Html, span, text)
import Html.Attributes exposing (class, title)
import Ui.Badge as Badge


{-| "2160p · Dolby Vision · HEVC"
-}
videoSummary : VideoSummary -> String
videoSummary video =
    String.join " · " [ video.resolution.label, video.hdr.label, video.codec.label ]


{-| "TrueHD · Dolby Atmos · 7.1"
-}
audioSummary : AudioSummary -> String
audioSummary audio =
    [ Just audio.format.label, Maybe.map .label audio.immersive, Just audio.layout.label ]
        |> List.filterMap identity
        |> String.join " · "


{-| A badge saying the last probe failed, with why in its tooltip.
-}
probeFailed : String -> Html msg
probeFailed error =
    span [ title error ] [ Badge.view Badge.Red "Probe failed" ]


{-| The file's main video and audio, one line each, or why there are none.
-}
formats : Summary -> List (Html msg)
formats file =
    case file.probeError of
        Just error ->
            [ probeFailed error ]

        Nothing ->
            [ line (Maybe.map videoSummary file.video |> Maybe.withDefault "No video")
            , line (Maybe.map audioSummary file.audio |> Maybe.withDefault "No audio")
            ]


line : String -> Html msg
line content =
    span [ class "block truncate" ] [ text content ]
