module Api.History exposing (Entry(..), entryDecoder, list)

{-| History: the scans and audit runs, newest first, in one list (pages of
it, with `Api.pageDecoder`).

@docs Entry, entryDecoder, list

-}

import Api
import Api.Audit as Audit
import Api.Scan as Scan
import Json.Decode as Decode exposing (Decoder)


type Entry
    = Scan Scan.Scan
    | AuditRun Audit.Run


entryDecoder : Decoder Entry
entryDecoder =
    Decode.field "type" Decode.string
        |> Decode.andThen
            (\kind ->
                case kind of
                    "scan" ->
                        Decode.map Scan Scan.decoder

                    "audit_run" ->
                        Decode.map AuditRun Audit.runDecoder

                    _ ->
                        Decode.fail ("unknown kind of job " ++ kind)
            )


{-| Page `page` (from 1), newest first.
-}
list : Int -> (Result Api.Error (Api.Page Entry) -> msg) -> Cmd msg
list page toMsg =
    Api.get ("/history?page=" ++ String.fromInt page) (Api.expectJson toMsg (Api.pageDecoder entryDecoder))
