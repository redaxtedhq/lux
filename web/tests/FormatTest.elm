module FormatTest exposing (suite)

import Api.Preferences as Preferences
import Expect
import Format
import Html.Attributes exposing (attribute)
import Test exposing (Test, describe, test)
import Test.Html.Query as Query
import Test.Html.Selector as Selector
import Time


suite : Test
suite =
    let
        -- 2024-12-05T09:07:00.123Z
        time =
            Time.millisToPosix 1733389620123

        chosen =
            { dateFormat = Preferences.YearMonthDay
            , timeFormat = Preferences.TwelveHour
            , numberFormat = Preferences.SpaceComma
            , timeZone = Just "Pacific/Honolulu"
            }
    in
    describe "Format"
        [ test "a time is left to the browser, with the preferences" <|
            \_ ->
                Format.dateTime chosen time
                    |> Query.fromHtml
                    |> Query.has
                        [ Selector.tag "lux-time"
                        , Selector.attribute (attribute "datetime" "2024-12-05T09:07:00.123Z")
                        , Selector.attribute (attribute "format" "date-time")
                        , Selector.attribute (attribute "date-format" "year_month_day")
                        , Selector.attribute (attribute "time-format" "twelve_hour")
                        , Selector.attribute (attribute "time-zone" "Pacific/Honolulu")
                        ]
        , test "a date, in the browser's zone" <|
            \_ ->
                Format.date Preferences.defaults time
                    |> Query.fromHtml
                    |> Expect.all
                        [ Query.has
                            [ Selector.attribute (attribute "format" "date")
                            , Selector.attribute (attribute "date-format" "month_day_year")
                            ]
                        , Query.hasNot [ Selector.attribute (attribute "time-zone" "Pacific/Honolulu") ]
                        ]
        , test "count groups thousands" <|
            \_ ->
                List.map (Format.count Preferences.defaults) [ 0, 7, 999, 1000, 1204, 1000000, 12345678, -1204 ]
                    |> Expect.equal [ "0", "7", "999", "1,000", "1,204", "1,000,000", "12,345,678", "-1,204" ]
        , test "count follows the number format" <|
            \_ ->
                [ Preferences.PeriodComma, Preferences.SpaceComma ]
                    |> List.map (\format -> Format.count { chosen | numberFormat = format } 1234567)
                    |> Expect.equal [ "1.234.567", "1\u{00A0}234\u{00A0}567" ]
        , test "decimal rounds, and follows the number format" <|
            \_ ->
                [ Format.decimal Preferences.defaults 1 1234.56
                , Format.decimal Preferences.defaults 2 0.005
                , Format.decimal Preferences.defaults 0 2.5
                , Format.decimal Preferences.defaults 1 -0.04
                , Format.decimal { chosen | numberFormat = Preferences.PeriodComma } 1 1234.56
                , Format.decimal chosen 1 1234.56
                ]
                    |> Expect.equal [ "1,234.6", "0.01", "3", "0.0", "1.234,6", "1\u{00A0}234,6" ]
        , test "sizes are in decimal units" <|
            \_ ->
                List.map (Format.size Preferences.defaults) [ 0, 999, 1000, 1048576, 61234567890, 999960, 4700000000000 ]
                    |> Expect.equal [ "0 B", "999 B", "1.0 kB", "1.0 MB", "61.2 GB", "1.0 MB", "4.7 TB" ]
        , test "durations" <|
            \_ ->
                List.map Format.duration [ 0, 38900, 2530000, 9351040, 3600000 ]
                    |> Expect.equal [ "0s", "38s", "42m 10s", "2h 35m", "1h 0m" ]
        , test "running times" <|
            \_ ->
                List.map (Format.runningTime Preferences.defaults) [ 9351040, 86400000, 6907000000, 100000 * 86400000 ]
                    |> Expect.equal [ "2h 35m", "1d 0h", "79d 22h", "100,000d 0h" ]
        , test "bit rates" <|
            \_ ->
                List.map (Format.bitRate Preferences.defaults) [ 640000, 999600, 24312345, 1536000 ]
                    |> Expect.equal [ "640 kb/s", "1.0 Mb/s", "24.3 Mb/s", "1.5 Mb/s" ]
        , test "sample and frame rates drop trailing zeros" <|
            \_ ->
                [ Format.sampleRate Preferences.defaults 48000
                , Format.sampleRate Preferences.defaults 44100
                , Format.frameRate Preferences.defaults 23.976023976
                , Format.frameRate Preferences.defaults 24
                , Format.frameRate { chosen | numberFormat = Preferences.PeriodComma } 29.97
                ]
                    |> Expect.equal [ "48 kHz", "44.1 kHz", "23.976 fps", "24 fps", "29,97 fps" ]
        ]
