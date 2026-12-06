module Ui.Audit exposing (findingCount, severity)

{-| How an audit is shown, wherever it is.
-}

import Api.Preferences exposing (Preferences)
import Api.Severity as Severity exposing (Severity)
import Format
import Html exposing (Html)
import Ui.Badge as Badge


severity : Severity -> Html msg
severity level =
    case level of
        Severity.Error ->
            Badge.view Badge.Red "Error"

        Severity.Warning ->
            Badge.view Badge.Yellow "Warning"

        Severity.Info ->
            Badge.view Badge.Gray "Info"


{-| "3 files", "1 file", "No files", or "Not run yet".
-}
findingCount : Preferences -> Maybe Int -> String
findingCount preferences count =
    case count of
        Nothing ->
            "Not run yet"

        Just 0 ->
            "No files"

        Just 1 ->
            "1 file"

        Just n ->
            Format.count preferences n ++ " files"
