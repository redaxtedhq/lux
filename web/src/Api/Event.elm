module Api.Event exposing (Event(..), decoder)

{-| What happens in the background, as `GET /api/events` tells it.

Events are hints: a page that sees one fetches what it shows again, rather than
patching its copy. The exception is a scan's progress, which carries the
whole scan, as `GET /api/scans/{id}` would send it. Only what the pages use is
decoded.

@docs Event, decoder

-}

import Api.Audit as Audit
import Api.Scan as Scan exposing (Scan)
import Json.Decode as Decode exposing (Decoder)


type Event
    = ScanStarted Scan.Id
      -- Sent once a second while a scan runs, never after it has finished.
    | ScanProgress Scan
    | LibraryScanStarted
      -- Recorded, with the library's new scan time if it completed.
    | LibraryScanFinished
      -- Recorded: another job can start.
    | ScanFinished Scan.Id
    | AuditRunStarted Audit.RunId
      -- Recorded, with its findings if it completed.
    | AuditRunFinished Audit.RunId Audit.RunStatus
      -- Some events were missed: everything should be fetched again.
    | Resync


decoder : Decoder Event
decoder =
    Decode.field "type" Decode.string
        |> Decode.andThen
            (\kind ->
                case kind of
                    "scan_started" ->
                        Decode.map ScanStarted (Decode.field "scanId" Scan.idDecoder)

                    "scan_progress" ->
                        Decode.map ScanProgress (Decode.field "scan" Scan.decoder)

                    "library_scan_started" ->
                        Decode.succeed LibraryScanStarted

                    "library_scan_finished" ->
                        Decode.succeed LibraryScanFinished

                    "scan_finished" ->
                        Decode.map ScanFinished (Decode.field "scanId" Scan.idDecoder)

                    "audit_run_started" ->
                        Decode.map AuditRunStarted (Decode.field "auditRunId" Audit.runIdDecoder)

                    "audit_run_finished" ->
                        Decode.map2 AuditRunFinished
                            (Decode.field "auditRunId" Audit.runIdDecoder)
                            (Decode.field "status" Audit.runStatusDecoder)

                    "resync" ->
                        Decode.succeed Resync

                    _ ->
                        Decode.fail ("unknown event type " ++ kind)
            )
