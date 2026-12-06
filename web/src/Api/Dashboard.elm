module Api.Dashboard exposing
    ( Dashboard, Totals, LibraryStats, LastScan, Count, VideoBreakdown, AudioBreakdown, AuditsSummary, FilesBySeverity
    , decoder, get
    )

{-| The dashboard: what's in the libraries, at a glance.

@docs Dashboard, Totals, LibraryStats, LastScan, Count, VideoBreakdown, AudioBreakdown, AuditsSummary, FilesBySeverity
@docs decoder, get

-}

import Api
import Api.Audit as Audit
import Api.Library as Library
import Api.MediaFile as MediaFile
import Api.Scan as Scan
import Iso8601
import Json.Decode as Decode exposing (Decoder)
import Time


type alias Dashboard =
    { totals : Totals

    -- By name, with the disabled ones.
    , libraries : List LibraryStats

    -- The files' main video and audio tracks.
    , video : VideoBreakdown
    , audio : AudioBreakdown
    , audits : AuditsSummary

    -- Newest first.
    , recentlyProbed : List MediaFile.Summary
    }


type alias Totals =
    { files : Int
    , sizeBytes : Int

    -- Of the files probed successfully.
    , durationMs : Int
    , probeFailures : Int
    }


type alias LibraryStats =
    { libraryId : Library.Id
    , name : String
    , isEnabled : Bool
    , totals : Totals

    -- Its latest finished scan; `Nothing` if it was never scanned.
    , lastScan : Maybe LastScan
    }


type alias LastScan =
    { scanId : Scan.Id
    , status : Scan.LibraryStatus

    -- Why it failed, as a clause to follow "Couldn't scan Movies: ".
    , error : Maybe String
    , finishedAt : Time.Posix
    }


{-| How many files have a value, with its label. Lists of them come most
files first.
-}
type alias Count =
    { key : String
    , label : String
    , files : Int
    }


type alias VideoBreakdown =
    { resolutions : List Count
    , hdrFormats : List Count
    , codecs : List Count
    }


type alias AudioBreakdown =
    { formats : List Count

    -- Only the files that have it.
    , immersive : List Count
    , layouts : List Count
    }


type alias AuditsSummary =
    { -- The run the findings are from.
      lastRun : Maybe Audit.Run

    -- Files have changed since it started.
    , isOutdated : Bool

    -- `Nothing` until a run has completed.
    , files : Maybe FilesBySeverity
    }


{-| Files that break an audit, each once, under the most severe it breaks.
-}
type alias FilesBySeverity =
    { error : Int
    , warning : Int
    , info : Int
    }



-- DECODERS


decoder : Decoder Dashboard
decoder =
    Decode.map6 Dashboard
        (Decode.field "totals" totalsDecoder)
        (Decode.field "libraries" (Decode.list libraryStatsDecoder))
        (Decode.field "video"
            (Decode.map3 VideoBreakdown
                (Decode.field "resolutions" (Decode.list countDecoder))
                (Decode.field "hdrFormats" (Decode.list countDecoder))
                (Decode.field "codecs" (Decode.list countDecoder))
            )
        )
        (Decode.field "audio"
            (Decode.map3 AudioBreakdown
                (Decode.field "formats" (Decode.list countDecoder))
                (Decode.field "immersive" (Decode.list countDecoder))
                (Decode.field "layouts" (Decode.list countDecoder))
            )
        )
        (Decode.field "audits"
            (Decode.map3 AuditsSummary
                (Decode.field "lastRun" (Decode.nullable Audit.runDecoder))
                (Decode.field "isOutdated" Decode.bool)
                (Decode.field "files"
                    (Decode.nullable
                        (Decode.map3 FilesBySeverity
                            (Decode.field "error" Decode.int)
                            (Decode.field "warning" Decode.int)
                            (Decode.field "info" Decode.int)
                        )
                    )
                )
            )
        )
        (Decode.field "recentlyProbed" (Decode.list MediaFile.summaryDecoder))


{-| A library's totals are beside its other fields.
-}
totalsDecoder : Decoder Totals
totalsDecoder =
    Decode.map4 Totals
        (Decode.field "files" Decode.int)
        (Decode.field "sizeBytes" Decode.int)
        (Decode.field "durationMs" Decode.int)
        (Decode.field "probeFailures" Decode.int)


libraryStatsDecoder : Decoder LibraryStats
libraryStatsDecoder =
    Decode.map5 LibraryStats
        (Decode.field "libraryId" Library.idDecoder)
        (Decode.field "name" Decode.string)
        (Decode.field "isEnabled" Decode.bool)
        totalsDecoder
        (Decode.field "lastScan"
            (Decode.nullable
                (Decode.map4 LastScan
                    (Decode.field "scanId" Scan.idDecoder)
                    (Decode.field "status" Scan.libraryStatusDecoder)
                    (Decode.field "error" (Decode.nullable Decode.string))
                    (Decode.field "finishedAt" Iso8601.decoder)
                )
            )
        )


countDecoder : Decoder Count
countDecoder =
    Decode.map3 Count
        (Decode.field "key" Decode.string)
        (Decode.field "label" Decode.string)
        (Decode.field "files" Decode.int)


get : (Result Api.Error Dashboard -> msg) -> Cmd msg
get toMsg =
    Api.get "/dashboard" (Api.expectJson toMsg decoder)
