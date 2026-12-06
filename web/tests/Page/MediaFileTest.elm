module Page.MediaFileTest exposing (suite)

import Api
import Api.Audit as Audit
import Api.Event as Event
import Api.MediaFile as MediaFile
import ContractFixtures
import EventStream
import Expect
import Json.Decode as Decode
import Page.MediaFile as Page exposing (Msg(..), Report(..))
import Remote exposing (Remote(..))
import Test exposing (Test, describe, test)


suite : Test
suite =
    describe "Page.MediaFile"
        [ describe "the ffprobe report"
            [ test "is closed at first, and not asked for" <|
                \_ ->
                    open
                        |> Expect.all
                            [ .report >> Expect.equal Closed
                            , .reportRequest >> Expect.equal 0
                            ]
            , test "is asked for when it's opened" <|
                \_ ->
                    open
                        |> step ReportToggled
                        |> Expect.all
                            [ .report >> Expect.equal (Open Loading)
                            , .reportRequest >> Expect.equal 1
                            ]
            , test "is shown when it arrives" <|
                \_ ->
                    open
                        |> step ReportToggled
                        |> step (GotReport 1 (Ok "{}"))
                        |> .report
                        |> Expect.equal (Open (Loaded "{}"))
            , test "arriving after it was closed, stays closed" <|
                \_ ->
                    open
                        |> step ReportToggled
                        |> step ReportToggled
                        |> step (GotReport 1 (Ok "{}"))
                        |> .report
                        |> Expect.equal Closed
            , test "from an earlier request, is dropped" <|
                \_ ->
                    open
                        |> step ReportToggled
                        |> step ReportToggled
                        |> step ReportToggled
                        |> step (GotReport 1 (Ok "old"))
                        |> .report
                        |> Expect.equal (Open Loading)
            , test "is asked for again, with the file, when a scan finishes, if it's open" <|
                \_ ->
                    open
                        |> step ReportToggled
                        |> step (GotReport 1 (Ok "{}"))
                        |> step scanFinished
                        |> Expect.all
                            [ .reportRequest >> Expect.equal 2
                            , .fileRequest >> Expect.equal 2

                            -- The old one stays until the new one is here.
                            , .report >> Expect.equal (Open (Loaded "{}"))
                            ]
            , test "isn't asked for when a scan finishes, if it's closed" <|
                \_ ->
                    open
                        |> step scanFinished
                        |> Expect.all
                            [ .reportRequest >> Expect.equal 0
                            , .fileRequest >> Expect.equal 2
                            ]
            ]
        , test "an answer about the file from an earlier request is dropped" <|
            \_ ->
                open
                    |> step (StreamUpdated EventStream.Opened)
                    |> step (GotFile 1 (Err Api.Unreachable))
                    |> .file
                    |> Expect.equal Loading
        , test "the last run is forgotten when the overview can't be fetched again" <|
            \_ ->
                open
                    |> step (GotOverview 1 (Decode.decodeString Audit.overviewDecoder ContractFixtures.audits |> Result.mapError (\_ -> Api.Unreachable)))
                    |> (\known -> ( known.lastRun /= Nothing, known ))
                    |> Tuple.mapSecond (step scanFinished >> step (GotOverview 2 (Err Api.Unreachable)) >> .lastRun)
                    |> Expect.equal ( True, Nothing )
        , test "the file is fetched again when a run of the audits completes, not when one fails" <|
            \_ ->
                [ "completed", "failed" ]
                    |> List.map
                        (\status ->
                            open
                                |> step (received ("{\"type\":\"audit_run_finished\",\"auditRunId\":\"r\",\"status\":\"" ++ status ++ "\"}"))
                                |> .fileRequest
                        )
                    |> Expect.equal [ 2, 1 ]
        ]


scanFinished : Msg
scanFinished =
    received "{\"type\":\"scan_finished\",\"scanId\":\"s\",\"status\":\"completed\"}"


{-| An event, from its JSON. One that can't be decoded becomes an event the
page ignores, so a test that expects a fetch fails.
-}
received : String -> Msg
received json =
    StreamUpdated
        (EventStream.Received
            (Decode.decodeString Event.decoder json |> Result.withDefault Event.LibraryScanStarted)
        )


open : Page.Model
open =
    Tuple.first (Page.init (MediaFile.idFromUrl "01938f2d-0000-7000-8000-000000000002"))


step : Msg -> Page.Model -> Page.Model
step msg model =
    Tuple.first (Page.update msg model)
