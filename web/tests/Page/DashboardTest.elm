module Page.DashboardTest exposing (suite)

import Api
import Api.Dashboard as Dashboard exposing (Dashboard)
import Api.Event as Event
import Api.Preferences as Preferences
import ContractFixtures
import EventStream
import Expect exposing (Expectation)
import Html.Attributes exposing (href)
import Json.Decode as Decode
import Page.Dashboard as Page exposing (Msg(..))
import Remote exposing (Remote(..))
import Test exposing (Test, describe, test)
import Test.Html.Query as Query
import Test.Html.Selector as Selector


suite : Test
suite =
    describe "Page.Dashboard"
        [ describe "share"
            [ test "rounds to a whole percentage, and says when one is under 1%" <|
                \_ ->
                    [ Page.share 402 1341, Page.share 1 1341, Page.share 0 1341, Page.share 5 0, Page.share 7 7 ]
                        |> List.map .percent
                        |> Expect.equal [ "30%", "<1%", "0%", "0%", "100%" ]
            , test "the bar's fraction stays within the whole" <|
                \_ ->
                    [ Page.share 1 4, Page.share 9 4 ]
                        |> List.map .fraction
                        |> Expect.equal [ 0.25, 1 ]
            ]
        , describe "fetching again"
            [ test "when a library's scan, a scan or an audit run finishes, or on catching up" <|
                \_ ->
                    [ ContractFixtures.eventLibraryScanFinished
                    , ContractFixtures.eventScanFinished
                    , ContractFixtures.eventAuditRunFinished
                    , ContractFixtures.eventResync
                    ]
                        |> List.map (\json -> opened |> step (received json) |> .request)
                        |> Expect.equal [ 2, 2, 2, 2 ]
            , test "not on a scan's progress or a job's start" <|
                \_ ->
                    [ ContractFixtures.eventScanProgress
                    , ContractFixtures.eventScanStarted
                    , ContractFixtures.eventAuditRunStarted
                    ]
                        |> List.map (\json -> opened |> step (received json) |> .request)
                        |> Expect.equal [ 1, 1, 1 ]
            , test "an answer to an earlier request is dropped" <|
                \_ ->
                    opened
                        |> step (StreamUpdated EventStream.Opened)
                        |> step (GotDashboard 1 (Err Api.Unreachable))
                        |> .dashboard
                        |> Expect.equal Loading
            ]
        , describe "the view"
            [ test "links a library's probe failures to its failed files" <|
                \_ ->
                    withDashboard <|
                        \dashboard ->
                            render dashboard
                                |> Query.has
                                    [ Selector.tag "a"
                                    , Selector.attribute (href "/media?library=01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a51&probeFailed=true")
                                    ]
            , test "says a library is disabled, and why its last scan failed" <|
                \_ ->
                    withDashboard <|
                        \dashboard ->
                            render dashboard
                                |> Query.has
                                    [ Selector.containing [ Selector.text "Disabled" ]
                                    , Selector.containing [ Selector.text "Couldn't scan TV shows: its directory has no media files" ]
                                    ]
            , test "links the recently probed files to their pages" <|
                \_ ->
                    withDashboard <|
                        \dashboard ->
                            render dashboard
                                |> Query.has [ Selector.tag "a", Selector.attribute (href "/media/01938f2d-0000-7000-8000-000000000002") ]
            , test "without libraries, points to the Libraries page" <|
                \_ ->
                    withDashboard <|
                        \dashboard ->
                            render { dashboard | libraries = [] }
                                |> Query.has [ Selector.tag "a", Selector.attribute (href "/libraries") ]
            , test "before the audits have run, says so" <|
                \_ ->
                    withDashboard <|
                        \dashboard ->
                            let
                                audits =
                                    dashboard.audits
                            in
                            render { dashboard | audits = { audits | files = Nothing, lastRun = Nothing } }
                                |> Query.has [ Selector.containing [ Selector.text "The audits haven't run yet." ] ]
            ]
        ]



-- HELPERS


opened : Page.Model
opened =
    Tuple.first Page.init


step : Msg -> Page.Model -> Page.Model
step msg model =
    Tuple.first (Page.update msg model)


{-| An event, from its JSON. One that can't be decoded becomes an event the
page ignores, so a test that expects a fetch fails.
-}
received : String -> Msg
received json =
    StreamUpdated
        (EventStream.Received
            (Decode.decodeString Event.decoder json |> Result.withDefault Event.LibraryScanStarted)
        )


withDashboard : (Dashboard -> Expectation) -> Expectation
withDashboard check =
    case Decode.decodeString Dashboard.decoder ContractFixtures.dashboard of
        Ok dashboard ->
            check dashboard

        Err error ->
            Expect.fail (Decode.errorToString error)


render : Dashboard -> Query.Single Msg
render dashboard =
    { dashboard = Loaded dashboard, request = 1 }
        |> Page.view Preferences.defaults
        |> Query.fromHtml
