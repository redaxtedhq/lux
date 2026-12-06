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
        , test "count groups thousands" <|
            \_ ->
                List.map Format.count [ 0, 7, 999, 1000, 1204, 1000000, 12345678, -1204 ]
                    |> Expect.equal [ "0", "7", "999", "1,000", "1,204", "1,000,000", "12,345,678", "-1,204" ]
        ]
