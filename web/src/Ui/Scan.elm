module Ui.Scan exposing (libraries, panel)

{-| A scan, as it runs and once it has finished: what it covers, how far each
library's part has got, and what it did.
-}

import Api.Preferences exposing (Preferences)
import Api.Scan as Scan exposing (LibraryScan, Scan)
import Format
import Html exposing (Html, div, li, p, span, text, ul)
import Html.Attributes exposing (attribute, class, disabled, style)
import Html.Events exposing (onClick)
import Ui.Button as Button


{-| `onCancel` while it runs, `onDismiss` once it has finished.
`isCancelling` is a request to cancel it on its way.
-}
panel : { onCancel : msg, onDismiss : msg, isCancelling : Bool, preferences : Preferences } -> Scan -> Html msg
panel config scan =
    div [ class "rounded-lg bg-white px-6 py-5 shadow-xs ring-1 ring-gray-900/5" ]
        [ div [ class "flex items-start justify-between gap-x-6" ]
            [ div [ class "min-w-0" ]
                [ p [ attribute "role" "status", class "text-sm/6 font-semibold text-gray-900" ] [ text (title scan) ]
                , case scan.error of
                    Just error ->
                        p [ class "mt-1 text-sm text-red-700" ] [ text ("Couldn't finish the scan: " ++ error) ]

                    Nothing ->
                        text ""
                ]
            , if Scan.isRunning scan then
                Button.view Button.Secondary
                    [ onClick config.onCancel, disabled (scan.isCancelling || config.isCancelling) ]
                    (if scan.isCancelling || config.isCancelling then
                        "Cancelling…"

                     else
                        "Cancel scan"
                    )

              else
                Button.view Button.Secondary [ onClick config.onDismiss ] "Dismiss"
            ]
        , div [ class "mt-4" ] [ libraries config.preferences scan.libraries ]
        ]


{-| Each library's part of a scan: how far it has got, or what it did.
-}
libraries : Preferences -> List LibraryScan -> Html msg
libraries preferences parts =
    ul [ attribute "role" "list", class "divide-y divide-gray-100" ]
        (List.map (viewLibrary preferences) parts)


title : Scan -> String
title scan =
    case scan.status of
        Scan.Running ->
            if scan.isCancelling then
                "Cancelling the scan…"

            else
                case ( scan.libraryId, scan.libraries ) of
                    ( Just _, [ library ] ) ->
                        "Scanning " ++ library.libraryName ++ "…"

                    _ ->
                        "Scanning all libraries…"

        Scan.Completed ->
            "Scan finished"

        Scan.Cancelled ->
            "Scan cancelled"

        Scan.Failed ->
            "Scan failed"


viewLibrary : Preferences -> LibraryScan -> Html msg
viewLibrary preferences library =
    li [ class "flex flex-col gap-y-2 py-3" ]
        [ div [ class "flex items-baseline justify-between gap-x-4 text-sm" ]
            [ span [ class "font-medium text-gray-900" ] [ text library.libraryName ]
            , span [ class "text-right text-gray-500" ] [ text (progress preferences library) ]
            ]
        , case ( library.status, library.files.toProbe ) of
            ( Scan.LibraryRunning, Just toProbe ) ->
                bar (library.files.probed + library.files.failed) toProbe

            _ ->
                text ""
        , case library.error of
            Just error ->
                p [ class "text-sm text-red-700" ] [ text ("Couldn't scan " ++ library.libraryName ++ ": " ++ error) ]

            Nothing ->
                text ""
        ]


progress : Preferences -> LibraryScan -> String
progress preferences library =
    let
        files =
            library.files
    in
    case library.status of
        Scan.LibraryPending ->
            "Waiting"

        Scan.LibraryRunning ->
            case files.toProbe of
                Nothing ->
                    "Looking for files… " ++ found preferences files

                Just toProbe ->
                    "Probing " ++ Format.count preferences (files.probed + files.failed) ++ " of " ++ Format.count preferences toProbe ++ " · " ++ found preferences files

        Scan.LibraryCompleted ->
            summary preferences files

        Scan.LibraryCancelled ->
            "Cancelled · " ++ summary preferences files

        Scan.LibraryFailed ->
            "Failed · " ++ summary preferences files


found : Preferences -> Scan.Files -> String
found preferences files =
    Format.count preferences files.found ++ " found"


{-| What happened to the files, leaving out what didn't happen.
-}
summary : Preferences -> Scan.Files -> String
summary preferences files =
    [ Just (found preferences files)
    , counted preferences files.probed "probed"
    , counted preferences files.failed "failed to probe"
    , counted preferences files.removed "removed"
    ]
        |> List.filterMap identity
        |> String.join " · "


counted : Preferences -> Int -> String -> Maybe String
counted preferences n label =
    if n > 0 then
        Just (Format.count preferences n ++ " " ++ label)

    else
        Nothing


bar : Int -> Int -> Html msg
bar done total =
    let
        percent =
            if total > 0 then
                100 * done // total

            else
                100
    in
    div
        [ attribute "role" "progressbar"
        , attribute "aria-valuemin" "0"
        , attribute "aria-valuemax" (String.fromInt total)
        , attribute "aria-valuenow" (String.fromInt done)
        , class "h-1.5 overflow-hidden rounded-full bg-gray-200"
        ]
        [ div [ class "h-full rounded-full bg-indigo-600", style "width" (String.fromInt percent ++ "%") ] [] ]
