module Ui.Audit exposing (findingCount, severity)

{-| How an audit is shown, wherever it is.
-}

import Api.Audit as Audit
import Format
import Html exposing (Html)
import Ui.Badge as Badge


severity : Audit.Severity -> Html msg
severity level =
    case level of
        Audit.Error ->
            Badge.view Badge.Red "Error"

        Audit.Warning ->
            Badge.view Badge.Yellow "Warning"

        Audit.Info ->
            Badge.view Badge.Gray "Info"


{-| "3 files", "1 file", "No files", or "Not run yet".
-}
findingCount : Maybe Int -> String
findingCount count =
    case count of
        Nothing ->
            "Not run yet"

        Just 0 ->
            "No files"

        Just 1 ->
            "1 file"

        Just n ->
            Format.count n ++ " files"
