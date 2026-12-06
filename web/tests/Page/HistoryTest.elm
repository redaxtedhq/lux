module Page.HistoryTest exposing (suite)

import Api
import Api.Event as Event exposing (Event)
import Api.History as History exposing (Entry)
import Api.Scan as Scan exposing (Scan)
import ContractFixtures
import EventStream
import Expect exposing (Expectation)
import Json.Decode as Decode
import Page.History as Page exposing (Msg(..))
import Remote exposing (Remote(..))
import Test exposing (Test, describe, test)


suite : Test
suite =
    describe "Page.History"
        [ describe "a scan's progress"
            [ test "replaces its running entry" <|
                \_ ->
                    withRunning <|
                        \running ->
                            loaded
                                |> step (progress { running | isCancelling = True })
                                |> scanEntries
                                |> List.map .isCancelling
                                |> Expect.equal [ False, True ]
            , test "takes its entry to finished" <|
                \_ ->
                    withRunning <|
                        \running ->
                            loaded
                                |> step (progress { running | status = Scan.Completed })
                                |> scanEntries
                                |> List.map .status
                                |> Expect.equal [ Scan.Completed, Scan.Completed ]
            , test "can't take a finished entry back to running" <|
                \_ ->
                    withRunning <|
                        \running ->
                            loaded
                                |> step (progress { running | status = Scan.Completed })
                                |> step (progress running)
                                |> scanEntries
                                |> List.map .status
                                |> Expect.equal [ Scan.Completed, Scan.Completed ]
            , test "doesn't ask for the history again" <|
                \_ ->
                    withRunning <|
                        \running ->
                            loaded
                                |> step (progress running)
                                |> .request
                                |> Expect.equal 1
            ]
        , test "a job starting or finishing asks for the history again" <|
            \_ ->
                [ ContractFixtures.eventScanStarted
                , ContractFixtures.eventScanFinished
                , ContractFixtures.eventLibraryScanFinished
                , ContractFixtures.eventAuditRunStarted
                , ContractFixtures.eventAuditRunFinished
                , ContractFixtures.eventResync
                ]
                    |> List.map (\json -> loaded |> step (StreamUpdated (EventStream.Received (event json))) |> .request)
                    |> Expect.equal (List.repeat 6 2)
        , test "an answer to an earlier request is dropped" <|
            \_ ->
                loaded
                    |> step (StreamUpdated EventStream.Opened)
                    |> step (GotEntries 1 (Err Api.Unreachable))
                    |> .entries
                    |> Expect.equal (Remote.Loaded historyPage)
        ]



-- HELPERS


historyPage : Api.Page Entry
historyPage =
    Decode.decodeString (Api.pageDecoder History.entryDecoder) ContractFixtures.history
        |> Result.withDefault { results = [], total = 0, page = 1, pageSize = 50 }


{-| Checks something with the contract's running scan, as its progress event
has it.
-}
withRunning : (Scan -> Expectation) -> Expectation
withRunning check =
    case Decode.decodeString (Decode.field "scan" Scan.decoder) ContractFixtures.eventScanProgress of
        Ok scan ->
            check scan

        Err error ->
            Expect.fail (Decode.errorToString error)


{-| An event, from its JSON. One that can't be decoded becomes an event the
page ignores, so a test that expects a fetch fails.
-}
event : String -> Event
event json =
    Decode.decodeString Event.decoder json
        |> Result.withDefault Event.LibraryScanStarted


loaded : Page.Model
loaded =
    Tuple.first (Page.init 1)
        |> step (GotEntries 1 (Ok historyPage))


progress : Scan -> Msg
progress scan =
    StreamUpdated (EventStream.Received (Event.ScanProgress scan))


step : Msg -> Page.Model -> Page.Model
step msg model =
    Tuple.first (Page.update msg model)


scanEntries : Page.Model -> List Scan
scanEntries model =
    case model.entries of
        Loaded page ->
            List.filterMap
                (\entry ->
                    case entry of
                        History.Scan scan ->
                            Just scan

                        History.AuditRun _ ->
                            Nothing
                )
                page.results

        _ ->
            []
