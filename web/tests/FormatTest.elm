module FormatTest exposing (suite)

import Expect
import Format
import Test exposing (Test, describe, test)
import Time


suite : Test
suite =
    let
        -- 2024-12-05T09:07:00.123Z
        time =
            Time.millisToPosix 1733389620123
    in
    describe "Format"
        [ test "date" <|
            \_ -> Format.date Time.utc time |> Expect.equal "Dec 5, 2024"
        , test "dateTime pads hours and minutes" <|
            \_ -> Format.dateTime Time.utc time |> Expect.equal "Dec 5, 2024, 09:07"
        , test "the zone decides the day" <|
            \_ ->
                Format.dateTime (Time.customZone (-10 * 60) []) time
                    |> Expect.equal "Dec 4, 2024, 23:07"
        ]
