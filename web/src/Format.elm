module Format exposing (count, date, dateTime)

{-| Values formatted for display, in the browser's time zone.

Fixed formats for now; the user's preferences replace them later.

-}

import Time exposing (Month(..))


{-| "Dec 6, 2026"
-}
date : Time.Zone -> Time.Posix -> String
date zone time =
    monthName (Time.toMonth zone time)
        ++ " "
        ++ String.fromInt (Time.toDay zone time)
        ++ ", "
        ++ String.fromInt (Time.toYear zone time)


{-| "Dec 6, 2026, 14:05"
-}
dateTime : Time.Zone -> Time.Posix -> String
dateTime zone time =
    date zone time
        ++ ", "
        ++ twoDigits (Time.toHour zone time)
        ++ ":"
        ++ twoDigits (Time.toMinute zone time)


{-| "1,204"
-}
count : Int -> String
count n =
    if n < 0 then
        "-" ++ count (negate n)

    else if n < 1000 then
        String.fromInt n

    else
        count (n // 1000) ++ "," ++ String.padLeft 3 '0' (String.fromInt (modBy 1000 n))


twoDigits : Int -> String
twoDigits =
    String.fromInt >> String.padLeft 2 '0'


monthName : Month -> String
monthName month =
    case month of
        Jan ->
            "Jan"

        Feb ->
            "Feb"

        Mar ->
            "Mar"

        Apr ->
            "Apr"

        May ->
            "May"

        Jun ->
            "Jun"

        Jul ->
            "Jul"

        Aug ->
            "Aug"

        Sep ->
            "Sep"

        Oct ->
            "Oct"

        Nov ->
            "Nov"

        Dec ->
            "Dec"
