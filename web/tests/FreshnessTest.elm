module FreshnessTest exposing (suite)

import Expect
import Freshness exposing (Job)
import Test exposing (Test, describe, test)
import Time


job : String -> Int -> Bool -> Job String
job id startedAt isRunning =
    { id = id, startedAt = Time.millisToPosix startedAt, isRunning = isRunning }


suite : Test
suite =
    describe "Freshness.isNewer"
        [ test "anything is news when nothing is known" <|
            \_ ->
                Freshness.isNewer Nothing (job "a" 1 False)
                    |> Expect.equal True
        , test "a running job's news is taken in" <|
            \_ ->
                Freshness.isNewer (Just (job "a" 1 True)) (job "a" 1 False)
                    |> Expect.equal True
        , test "a finished job can't be taken back to running" <|
            \_ ->
                Freshness.isNewer (Just (job "a" 1 False)) (job "a" 1 True)
                    |> Expect.equal False
        , test "a finished job's repeated news changes nothing" <|
            \_ ->
                Freshness.isNewer (Just (job "a" 1 False)) (job "a" 1 False)
                    |> Expect.equal False
        , test "a later job is newer, whatever its state" <|
            \_ ->
                Freshness.isNewer (Just (job "a" 1 True)) (job "b" 2 False)
                    |> Expect.equal True
        , test "an earlier job is older" <|
            \_ ->
                Freshness.isNewer (Just (job "b" 2 False)) (job "a" 1 True)
                    |> Expect.equal False
        ]
