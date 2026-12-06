module Api.Audit exposing
    ( Overview, Audit, Finding
    , Run, RunId, runIdToString, RunStatus(..), isRunning
    , overviewDecoder, auditDecoder, findingDecoder, runDecoder, runIdDecoder, runStatusDecoder
    , overview, get, findings, startRun, activeRun, getRun
    )

{-| Audits: rules over the probed metadata, and the files that break them
(their findings). They run all at once, when the user asks, as a quick
background job; the findings are the last completed run's.

@docs Overview, Audit, Finding
@docs Run, RunId, runIdToString, RunStatus, isRunning
@docs overviewDecoder, auditDecoder, findingDecoder, runDecoder, runIdDecoder, runStatusDecoder
@docs overview, get, findings, startRun, activeRun, getRun

-}

import Api
import Api.Library as Library
import Api.MediaFile as MediaFile
import Api.Severity as Severity exposing (Severity)
import Iso8601
import Json.Decode as Decode exposing (Decoder)
import Json.Encode as Encode
import Time
import Url


{-| Every audit, with what the last completed run found.
-}
type alias Overview =
    { -- The run the findings are from.
      lastRun : Maybe Run

    -- Files were added or probed again since that run started.
    , isOutdated : Bool
    , audits : List Audit
    }


type alias Audit =
    { slug : String
    , name : String
    , description : String
    , severity : Severity

    -- `Nothing` until a run has completed.
    , findingCount : Maybe Int
    }


{-| A file that breaks an audit.
-}
type alias Finding =
    { mediaFileId : MediaFile.Id
    , fileName : String
    , path : String
    , libraryId : Library.Id
    , libraryName : String
    }


{-| One run of every audit.
-}
type alias Run =
    { id : RunId
    , status : RunStatus

    -- Why it failed: a clause to follow "Couldn't run the audits: ".
    , error : Maybe String
    , startedAt : Time.Posix
    , finishedAt : Maybe Time.Posix

    -- How many findings it made, counting a file once per audit it breaks.
    -- `Nothing` unless it completed.
    , findingCount : Maybe Int
    }


{-| Only ever from the server.
-}
type RunId
    = RunId String


runIdToString : RunId -> String
runIdToString (RunId id) =
    id


type RunStatus
    = Running
    | Completed
    | Failed


isRunning : Run -> Bool
isRunning run =
    run.status == Running



-- DECODERS


overviewDecoder : Decoder Overview
overviewDecoder =
    Decode.map3 Overview
        (Decode.field "lastRun" (Decode.nullable runDecoder))
        (Decode.field "isOutdated" Decode.bool)
        (Decode.field "audits" (Decode.list auditDecoder))


auditDecoder : Decoder Audit
auditDecoder =
    Decode.map5 Audit
        (Decode.field "slug" Decode.string)
        (Decode.field "name" Decode.string)
        (Decode.field "description" Decode.string)
        (Decode.field "severity" Severity.decoder)
        (Decode.field "findingCount" (Decode.nullable Decode.int))


findingDecoder : Decoder Finding
findingDecoder =
    Decode.map5 Finding
        (Decode.field "mediaFileId" MediaFile.idDecoder)
        (Decode.field "fileName" Decode.string)
        (Decode.field "path" Decode.string)
        (Decode.field "libraryId" Library.idDecoder)
        (Decode.field "libraryName" Decode.string)


runDecoder : Decoder Run
runDecoder =
    Decode.map6 Run
        (Decode.field "id" runIdDecoder)
        (Decode.field "status" runStatusDecoder)
        (Decode.field "error" (Decode.nullable Decode.string))
        (Decode.field "startedAt" Iso8601.decoder)
        (Decode.field "finishedAt" (Decode.nullable Iso8601.decoder))
        (Decode.field "findingCount" (Decode.nullable Decode.int))


runIdDecoder : Decoder RunId
runIdDecoder =
    Decode.map RunId Decode.string


runStatusDecoder : Decoder RunStatus
runStatusDecoder =
    enum
        [ ( "running", Running )
        , ( "completed", Completed )
        , ( "failed", Failed )
        ]


enum : List ( String, a ) -> Decoder a
enum values =
    Decode.string
        |> Decode.andThen
            (\text ->
                case List.filter (\( name, _ ) -> name == text) values of
                    ( _, value ) :: _ ->
                        Decode.succeed value

                    [] ->
                        Decode.fail ("unknown value " ++ text)
            )



-- REQUESTS


overview : (Result Api.Error Overview -> msg) -> Cmd msg
overview toMsg =
    Api.get "/audits" (Api.expectJson toMsg overviewDecoder)


get : String -> (Result Api.Error Audit -> msg) -> Cmd msg
get slug toMsg =
    Api.get (path slug) (Api.expectJson toMsg auditDecoder)


{-| Page `page` (from 1) of the files that break the audit, by name.
-}
findings : String -> Int -> (Result Api.Error (Api.Page Finding) -> msg) -> Cmd msg
findings slug page toMsg =
    Api.get (path slug ++ "/findings?page=" ++ String.fromInt page)
        (Api.expectJson toMsg (Api.pageDecoder findingDecoder))


{-| Runs every audit. It answers with the run, which may have finished
already.
-}
startRun : (Result Api.Error Run -> msg) -> Cmd msg
startRun toMsg =
    Api.post "/audit-runs" Encode.null (Api.expectJson toMsg runDecoder)


{-| The run in progress, if any.
-}
activeRun : (Result Api.Error (Maybe Run) -> msg) -> Cmd msg
activeRun toMsg =
    Api.get "/audit-runs/active" (Api.expectJson toMsg (Decode.nullable runDecoder))


getRun : RunId -> (Result Api.Error Run -> msg) -> Cmd msg
getRun id toMsg =
    Api.get ("/audit-runs/" ++ runIdToString id) (Api.expectJson toMsg runDecoder)


path : String -> String
path slug =
    "/audits/" ++ Url.percentEncode slug
