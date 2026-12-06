module Api.Scan exposing
    ( Scan, Id, idToString, idDecoder, Status(..), isRunning
    , LibraryScan, LibraryStatus(..), Files
    , decoder, libraryStatusDecoder, encodeStart
    , start, active, get, cancel
    )

{-| Scans: finding the media files in the libraries, and probing the new and
changed ones. One runs at a time, in the background; the server says how far
it has got, and its progress comes over the event stream (`Api.Event`).

@docs Scan, Id, idToString, idDecoder, Status, isRunning
@docs LibraryScan, LibraryStatus, Files
@docs decoder, libraryStatusDecoder, encodeStart
@docs start, active, get, cancel

-}

import Api
import Api.Library as Library
import Iso8601
import Json.Decode as Decode exposing (Decoder)
import Json.Encode as Encode
import Time


type alias Scan =
    { id : Id

    -- The library the user chose, or `Nothing` for every enabled one.
    , libraryId : Maybe Library.Id
    , status : Status

    -- Cancelling was asked for, and the scan is stopping.
    , isCancelling : Bool

    -- Why it failed: a clause to follow "Couldn't finish the scan: ".
    , error : Maybe String
    , startedAt : Time.Posix
    , finishedAt : Maybe Time.Posix

    -- In the order they're scanned.
    , libraries : List LibraryScan
    }


{-| Only ever from the server.
-}
type Id
    = Id String


idToString : Id -> String
idToString (Id id) =
    id


idDecoder : Decoder Id
idDecoder =
    Decode.map Id Decode.string


type Status
    = Running
    | Completed
    | Cancelled
    | Failed


isRunning : Scan -> Bool
isRunning scan =
    scan.status == Running


{-| One library's part of a scan.
-}
type alias LibraryScan =
    { libraryId : Library.Id
    , libraryName : String
    , status : LibraryStatus

    -- Why it failed: a clause to follow "Couldn't scan Movies: ".
    , error : Maybe String
    , startedAt : Maybe Time.Posix
    , finishedAt : Maybe Time.Posix
    , files : Files
    }


type LibraryStatus
    = LibraryPending
    | LibraryRunning
    | LibraryCompleted
    | LibraryCancelled
    | LibraryFailed


{-| What a library scan did with the files it found. `toProbe` (new or
changed files) is `Nothing` until it has finished looking for files.
-}
type alias Files =
    { found : Int
    , unchanged : Int
    , toProbe : Maybe Int
    , probed : Int
    , failed : Int
    , removed : Int
    }


decoder : Decoder Scan
decoder =
    Decode.map8 Scan
        (Decode.field "id" idDecoder)
        (Decode.field "libraryId" (Decode.nullable Library.idDecoder))
        (Decode.field "status" statusDecoder)
        (Decode.field "isCancelling" Decode.bool)
        (Decode.field "error" (Decode.nullable Decode.string))
        (Decode.field "startedAt" Iso8601.decoder)
        (Decode.field "finishedAt" (Decode.nullable Iso8601.decoder))
        (Decode.field "libraries" (Decode.list libraryScanDecoder))


statusDecoder : Decoder Status
statusDecoder =
    enum
        [ ( "running", Running )
        , ( "completed", Completed )
        , ( "cancelled", Cancelled )
        , ( "failed", Failed )
        ]


libraryScanDecoder : Decoder LibraryScan
libraryScanDecoder =
    Decode.map7 LibraryScan
        (Decode.field "libraryId" Library.idDecoder)
        (Decode.field "libraryName" Decode.string)
        (Decode.field "status" libraryStatusDecoder)
        (Decode.field "error" (Decode.nullable Decode.string))
        (Decode.field "startedAt" (Decode.nullable Iso8601.decoder))
        (Decode.field "finishedAt" (Decode.nullable Iso8601.decoder))
        (Decode.field "files" filesDecoder)


libraryStatusDecoder : Decoder LibraryStatus
libraryStatusDecoder =
    enum
        [ ( "pending", LibraryPending )
        , ( "running", LibraryRunning )
        , ( "completed", LibraryCompleted )
        , ( "cancelled", LibraryCancelled )
        , ( "failed", LibraryFailed )
        ]


filesDecoder : Decoder Files
filesDecoder =
    Decode.map6 Files
        (Decode.field "found" Decode.int)
        (Decode.field "unchanged" Decode.int)
        (Decode.field "toProbe" (Decode.nullable Decode.int))
        (Decode.field "probed" Decode.int)
        (Decode.field "failed" Decode.int)
        (Decode.field "removed" Decode.int)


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


{-| The body of a request to scan one library, or every enabled one.
-}
encodeStart : Maybe Library.Id -> Encode.Value
encodeStart libraryId =
    Encode.object
        [ ( "libraryId"
          , case libraryId of
                Just id ->
                    Encode.string (Library.idToString id)

                Nothing ->
                    Encode.null
          )
        ]


{-| Starts a scan of one library, or of every enabled one.
-}
start : Maybe Library.Id -> (Result Api.Error Scan -> msg) -> Cmd msg
start libraryId toMsg =
    Api.post "/scans" (encodeStart libraryId) (Api.expectJson toMsg decoder)


{-| The scan that's running, if any.
-}
active : (Result Api.Error (Maybe Scan) -> msg) -> Cmd msg
active toMsg =
    Api.get "/scans/active" (Api.expectJson toMsg (Decode.nullable decoder))


get : Id -> (Result Api.Error Scan -> msg) -> Cmd msg
get id toMsg =
    Api.get (path id) (Api.expectJson toMsg decoder)


{-| Asks the scan to stop. It answers with the scan as it stops.
-}
cancel : Id -> (Result Api.Error Scan -> msg) -> Cmd msg
cancel id toMsg =
    Api.post (path id ++ "/cancel") Encode.null (Api.expectJson toMsg decoder)


path : Id -> String
path id =
    "/scans/" ++ idToString id
