module ContractTest exposing (suite)

{-| The decoders accept what the server sends, and the encoders produce what
it accepts, checked against the fixtures the server's tests render (see
`ContractFixtures`).
-}

import Api
import Api.Audit as Audit
import Api.Event as Event exposing (Event)
import Api.Library as Library
import Api.MediaFile as MediaFile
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
        , describe "audits"
            [ test "after a run" <|
                \_ ->
                    decode Audit.overviewDecoder ContractFixtures.audits
                        |> Result.map
                            (\overview ->
                                { lastRun = Maybe.map summarizeRun overview.lastRun
                                , isOutdated = overview.isOutdated
                                , audits = List.take 3 overview.audits |> List.map (\audit -> ( audit.slug, audit.severity, audit.findingCount ))
                                , count = List.length overview.audits
                                }
                            )
                        |> Expect.equal
                            (Ok
                                { lastRun =
                                    Just
                                        { id = "01938f2c-0000-7000-8000-000000000001"
                                        , status = Audit.Completed
                                        , error = Nothing
                                        , startedAt = 1765012500000
                                        , finishedAt = Just 1765012501234
                                        }
                                , isOutdated = True
                                , audits =
                                    [ ( "audio-7-1-without-eac3", Audit.Error, Just 0 )
                                    , ( "dts-hd-ma-without-eac3", Audit.Error, Just 0 )
                                    , ( "dts-x-without-eac3", Audit.Error, Just 1 )
                                    ]
                                , count = 11
                                }
                            )
            , test "never run" <|
                \_ ->
                    decode Audit.overviewDecoder ContractFixtures.auditsNeverRun
                        |> Result.map
                            (\overview ->
                                ( overview.lastRun == Nothing
                                , List.map .findingCount overview.audits |> List.all ((==) Nothing)
                                , List.map .severity overview.audits |> List.member Audit.Info
                                )
                            )
                        |> Expect.equal (Ok ( True, True, True ))
            , test "one audit" <|
                \_ ->
                    decode Audit.auditDecoder ContractFixtures.audit
                        |> Result.map (\audit -> ( audit.slug, audit.name, audit.findingCount ))
                        |> Expect.equal (Ok ( "truehd-without-eac3", "TrueHD without an E-AC-3 fallback", Just 2 ))
            , test "findings" <|
                \_ ->
                    decode (Api.pageDecoder Audit.findingDecoder) ContractFixtures.auditFindings
                        |> Result.map
                            (\page ->
                                ( ( page.total, page.page, page.pageSize )
                                , List.map
                                    (\finding ->
                                        ( MediaFile.idToString finding.mediaFileId
                                        , ( finding.fileName, finding.libraryName )
                                        , ( Library.idToString finding.libraryId, String.startsWith "/media/movies/" finding.path )
                                        )
                                    )
                                    page.results
                                )
                            )
                        |> Expect.equal
                            (Ok
                                ( ( 2, 1, 50 )
                                , [ ( "01938f2d-0000-7000-8000-000000000001"
                                    , ( "Blade Runner 2049 (2017).mkv", "Movies" )
                                    , ( "01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a51", True )
                                    )
                                  , ( "01938f2d-0000-7000-8000-000000000002"
                                    , ( "Dune (2021).mkv", "Movies" )
                                    , ( "01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a51", True )
                                    )
                                  ]
                                )
                            )
            , test "a run in progress" <|
                \_ ->
                    decode Audit.runDecoder ContractFixtures.auditRunRunning
                        |> Result.map summarizeRun
                        |> Expect.equal
                            (Ok
                                { id = "01938f2c-0000-7000-8000-000000000002"
                                , status = Audit.Running
                                , error = Nothing
                                , startedAt = 1765012600000
                                , finishedAt = Nothing
                                }
                            )
            , test "a failed run" <|
                \_ ->
                    decode Audit.runDecoder ContractFixtures.auditRunFailed
                        |> Result.map (\run -> ( run.status, run.error ))
                        |> Expect.equal (Ok ( Audit.Failed, Just "the database failed; the server's log has the details" ))
            , test "no run in progress" <|
                \_ ->
                    decode (Decode.nullable Audit.runDecoder) ContractFixtures.noActiveAuditRun
                        |> Expect.equal (Ok Nothing)
            ]
        , describe "events"
            (List.map
                (\( name, json, expected ) ->
                    test name <|
                        \_ ->
                            decode Event.decoder json
                                |> Result.map summarizeEvent
                                |> Expect.equal (Ok expected)
                )
                [ ( "scan started", ContractFixtures.eventScanStarted, "scan started 01938f2b-0000-7000-8000-000000000001" )
                , ( "library scan started", ContractFixtures.eventLibraryScanStarted, "library scan started" )
                , ( "scan progress", ContractFixtures.eventScanProgress, "scan 01938f2b-0000-7000-8000-000000000001 running: Anime, Movies, TV shows" )
                , ( "library scan finished", ContractFixtures.eventLibraryScanFinished, "library scan finished" )
                , ( "scan finished", ContractFixtures.eventScanFinished, "scan finished 01938f2b-0000-7000-8000-000000000002" )
                , ( "audit run started", ContractFixtures.eventAuditRunStarted, "audit run started 01938f2c-0000-7000-8000-000000000002" )
                , ( "audit run finished", ContractFixtures.eventAuditRunFinished, "audit run finished 01938f2c-0000-7000-8000-000000000003: failed" )
                , ( "resync", ContractFixtures.eventResync, "resync" )
                ]
            )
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
            , test "audit running" <|
                \_ ->
                    decode Api.problemDecoder ContractFixtures.errorAuditRunning
                        |> Result.map .code
                        |> Expect.equal (Ok "audit_running")
            , test "audit not found" <|
                \_ ->
                    decode Api.problemDecoder ContractFixtures.errorAuditNotFound
                        |> Result.map .code
                        |> Expect.equal (Ok "audit_not_found")
            ]
        ]


{-| What an event says, in a form tests can compare: ids are opaque.
-}
summarizeEvent : Event -> String
summarizeEvent event =
    case event of
        Event.ScanStarted id ->
            "scan started " ++ Scan.idToString id

        Event.ScanProgress scan ->
            "scan "
                ++ Scan.idToString scan.id
                ++ (if Scan.isRunning scan then
                        " running: "

                    else
                        " not running: "
                   )
                ++ String.join ", " (List.map .libraryName scan.libraries)

        Event.LibraryScanStarted ->
            "library scan started"

        Event.LibraryScanFinished ->
            "library scan finished"

        Event.ScanFinished id ->
            "scan finished " ++ Scan.idToString id

        Event.AuditRunStarted id ->
            "audit run started " ++ Audit.runIdToString id

        Event.AuditRunFinished id status ->
            "audit run finished "
                ++ Audit.runIdToString id
                ++ (case status of
                        Audit.Running ->
                            ": running"

                        Audit.Completed ->
                            ": completed"

                        Audit.Failed ->
                            ": failed"
                   )

        Event.Resync ->
            "resync"


summarizeRun :
    Audit.Run
    ->
        { id : String
        , status : Audit.RunStatus
        , error : Maybe String
        , startedAt : Int
        , finishedAt : Maybe Int
        }
summarizeRun run =
    { id = Audit.runIdToString run.id
    , status = run.status
    , error = run.error
    , startedAt = Time.posixToMillis run.startedAt
    , finishedAt = Maybe.map Time.posixToMillis run.finishedAt
    }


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
