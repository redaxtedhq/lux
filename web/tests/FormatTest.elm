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
        ]
