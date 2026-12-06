module ContractTest exposing (suite)

{-| The decoders accept what the server sends, and the encoders produce what
it accepts, checked against the fixtures the server's tests render (see
`ContractFixtures`).
-}

import Api
import Api.Library as Library
import Api.Scan as Scan
import ContractFixtures
import Dict
import Expect
import Json.Decode as Decode exposing (Decoder)
import Json.Encode as Encode
import Test exposing (Test, describe, test)
import Time


suite : Test
suite =
    describe "contract"
        [ test "health" <|
            \_ ->
                decode Api.buildDecoder ContractFixtures.health
                    |> Expect.equal (Ok { version = "2026.12.06-1", commit = "8e17fbf" })
        , test "libraries" <|
            \_ ->
                decode (Decode.list Library.decoder) ContractFixtures.libraries
                    |> Result.map
                        (List.map
                            (\library ->
                                { id = Library.idToString library.id
                                , name = library.name
                                , path = library.path
                                , isEnabled = library.isEnabled
                                , lastScannedAt = Maybe.map Time.posixToMillis library.lastScannedAt
                                , createdAt = Time.posixToMillis library.createdAt
                                , updatedAt = Time.posixToMillis library.updatedAt
                                }
                            )
                        )
                    |> Expect.equal
                        (Ok
                            [ { id = "01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a51"
                              , name = "Movies"
                              , path = "/media/movies"
                              , isEnabled = True
                              , lastScannedAt = Just 1765012345678
                              , createdAt = 1764000000000
                              , updatedAt = 1764500000000
                              }
                            , { id = "01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a52"
                              , name = "TV shows"
                              , path = "/media/tv"
                              , isEnabled = False
                              , lastScannedAt = Nothing
                              , createdAt = 1764000000000
                              , updatedAt = 1764000000000
                              }
                            ]
                        )
        , test "library fields" <|
            \_ ->
                decode Decode.value ContractFixtures.libraryFields
                    |> Result.map canonical
                    |> Expect.equal
                        (Ok (canonical (Library.encodeFields { name = "Movies", path = "/media/movies", isEnabled = True })))
        , describe "scans"
            [ test "running" <|
                \_ ->
                    decode Scan.decoder ContractFixtures.scanRunning
                        |> Result.map
                            (\scan ->
                                { id = Scan.idToString scan.id
                                , libraryId = Maybe.map Library.idToString scan.libraryId
                                , status = scan.status
                                , isCancelling = scan.isCancelling
                                , error = scan.error
                                , startedAt = Time.posixToMillis scan.startedAt
                                , finishedAt = Maybe.map Time.posixToMillis scan.finishedAt
                                , libraries = List.map summarize scan.libraries
                                }
                            )
                        |> Expect.equal
                            (Ok
                                { id = "01938f2b-0000-7000-8000-000000000001"
                                , libraryId = Nothing
                                , status = Scan.Running
                                , isCancelling = False
                                , error = Nothing
                                , startedAt = 1765012300000
                                , finishedAt = Nothing
                                , libraries =
                                    [ { libraryId = "01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a50"
                                      , libraryName = "Anime"
                                      , status = Scan.LibraryCompleted
                                      , error = Nothing
                                      , startedAt = Just 1765012300010
                                      , finishedAt = Just 1765012345678
                                      , files = { found = 1204, unchanged = 1190, toProbe = Just 14, probed = 13, failed = 1, removed = 2 }
                                      }
                                    , { libraryId = "01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a51"
                                      , libraryName = "Movies"
                                      , status = Scan.LibraryRunning
                                      , error = Nothing
                                      , startedAt = Just 1765012345700
                                      , finishedAt = Nothing
                                      , files = { found = 812, unchanged = 790, toProbe = Just 22, probed = 5, failed = 0, removed = 0 }
                                      }
                                    , { libraryId = "01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a52"
                                      , libraryName = "TV shows"
                                      , status = Scan.LibraryPending
                                      , error = Nothing
                                      , startedAt = Nothing
                                      , finishedAt = Nothing
                                      , files = { found = 0, unchanged = 0, toProbe = Nothing, probed = 0, failed = 0, removed = 0 }
                                      }
                                    ]
                                }
                            )
            , test "finished" <|
                \_ ->
                    decode Scan.decoder ContractFixtures.scanFinished
                        |> Result.map
                            (\scan ->
                                ( ( Maybe.map Library.idToString scan.libraryId, scan.status, Maybe.map Time.posixToMillis scan.finishedAt )
                                , List.map (\library -> ( library.status, library.error |> Maybe.map (String.contains "mounted") )) scan.libraries
                                )
                            )
                        |> Expect.equal
                            (Ok
                                ( ( Just "01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a52", Scan.Completed, Just 1765012400500 )
                                , [ ( Scan.LibraryFailed, Just True ) ]
                                )
                            )
            , test "none active" <|
                \_ ->
                    decode (Decode.nullable Scan.decoder) ContractFixtures.noActiveScan
                        |> Expect.equal (Ok Nothing)
            , test "starting every enabled library" <|
                \_ ->
                    decode Decode.value ContractFixtures.startScanAll
                        |> Result.map canonical
                        |> Expect.equal (Ok (canonical (Scan.encodeStart Nothing)))
            , test "starting one library" <|
                \_ ->
                    -- The id is opaque, so it comes from the fixture itself.
                    decode (Decode.field "libraryId" Library.idDecoder) ContractFixtures.startScanLibrary
                        |> Result.map (Just >> Scan.encodeStart >> canonical)
                        |> Expect.equal (decode Decode.value ContractFixtures.startScanLibrary |> Result.map canonical)
            ]
        , describe "errors"
            [ test "without fields" <|
                \_ ->
                    decode Api.problemDecoder ContractFixtures.errorLibraryNotFound
                        |> Expect.equal
                            (Ok
                                { code = "library_not_found"
                                , message = "no library has this id"
                                , fields = Dict.empty
                                , requestId = Nothing
                                }
                            )
            , test "with fields" <|
                \_ ->
                    decode Api.problemDecoder ContractFixtures.errorValidationFailed
                        |> Result.map (\problem -> ( problem.code, Dict.keys problem.fields ))
                        |> Expect.equal (Ok ( "validation_failed", [ "name", "path" ] ))
            , test "scan running" <|
                \_ ->
                    decode Api.problemDecoder ContractFixtures.errorScanRunning
                        |> Result.map .code
                        |> Expect.equal (Ok "scan_running")
            ]
        ]


summarize :
    Scan.LibraryScan
    ->
        { libraryId : String
        , libraryName : String
        , status : Scan.LibraryStatus
        , error : Maybe String
        , startedAt : Maybe Int
        , finishedAt : Maybe Int
        , files : Scan.Files
        }
summarize library =
    { libraryId = Library.idToString library.libraryId
    , libraryName = library.libraryName
    , status = library.status
    , error = library.error
    , startedAt = Maybe.map Time.posixToMillis library.startedAt
    , finishedAt = Maybe.map Time.posixToMillis library.finishedAt
    , files = library.files
    }


decode : Decoder a -> String -> Result String a
decode decoder json =
    Decode.decodeString decoder json
        |> Result.mapError Decode.errorToString


{-| A flat JSON object as a string with its keys sorted, so two objects
compare equal whatever order their keys were written in.
-}
canonical : Encode.Value -> String
canonical value =
    case Decode.decodeValue (Decode.keyValuePairs Decode.value) value of
        Ok pairs ->
            pairs
                |> List.sortBy Tuple.first
                |> Encode.object
                |> Encode.encode 0

        Err error ->
            Decode.errorToString error
