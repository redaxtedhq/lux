module Format exposing
    ( date, dateTime
    , count, decimal, size, duration, runningTime, bitRate, sampleRate, frameRate
    )

{-| Values formatted for display, the way the user's preferences say.

Times are formatted by the browser, by the `<lux-time>` element in
`main.js`: it knows each time zone's rules, so a summer date shows summer
time even in winter, which a fixed offset from Elm's `Time.here` can't.

Sizes and rates use decimal units (1 GB is 1,000,000,000 bytes), as drive
makers and the old app do.


# Times

@docs date, dateTime


# Numbers

@docs count, decimal, size, duration, runningTime, bitRate, sampleRate, frameRate

-}

import Api.Preferences as Preferences exposing (Preferences)
import Html exposing (Html)
import Html.Attributes exposing (attribute)
import Iso8601
import Time


{-| "Dec 6, 2026", "6 Dec 2026" or "2026-12-06".
-}
date : Preferences -> Time.Posix -> Html msg
date =
    time "date"


{-| "Dec 6, 2026, 14:05", "6 Dec 2026, 2:05 PM", "2026-12-06 14:05", …
-}
dateTime : Preferences -> Time.Posix -> Html msg
dateTime =
    time "date-time"


time : String -> Preferences -> Time.Posix -> Html msg
time format preferences posix =
    Html.node "lux-time"
        (attribute "datetime" (Iso8601.fromTime posix)
            :: attribute "format" format
            :: attribute "date-format" (Preferences.dateFormatToString preferences.dateFormat)
            :: attribute "time-format" (Preferences.timeFormatToString preferences.timeFormat)
            :: (case preferences.timeZone of
                    Just zone ->
                        [ attribute "time-zone" zone ]

                    Nothing ->
                        []
               )
        )
        []


{-| "1,204", "1.204" or "1 204" (with a no-break space).
-}
count : Preferences -> Int -> String
count preferences n =
    let
        separator =
            case preferences.numberFormat of
                Preferences.CommaPeriod ->
                    ","

                Preferences.PeriodComma ->
                    "."

                Preferences.SpaceComma ->
                    "\u{00A0}"

        group m =
            if m < 1000 then
                String.fromInt m

            else
                group (m // 1000) ++ separator ++ String.padLeft 3 '0' (String.fromInt (modBy 1000 m))
    in
    if n < 0 then
        "-" ++ group (negate n)

    else
        group n


{-| `n` rounded to `places` digits after the decimal mark, with grouped
thousands: "1,234.5", "1.234,5" or "1 234,5".
-}
decimal : Preferences -> Int -> Float -> String
decimal preferences places n =
    let
        scale =
            10 ^ max 0 places

        scaled =
            round (abs n * toFloat scale)

        sign =
            if n < 0 && scaled > 0 then
                "-"

            else
                ""
    in
    if places <= 0 then
        sign ++ count preferences scaled

    else
        sign
            ++ count preferences (scaled // scale)
            ++ decimalMark preferences
            ++ String.padLeft places '0' (String.fromInt (modBy scale scaled))


{-| Like `decimal`, without the zeros at the end of the fraction: "23.976",
"24".
-}
trimmed : Preferences -> Int -> Float -> String
trimmed preferences places n =
    let
        mark =
            decimalMark preferences

        dropZeros digits =
            if String.endsWith "0" digits then
                dropZeros (String.dropRight 1 digits)

            else
                digits
    in
    case String.split mark (decimal preferences places n) of
        [ whole, fraction ] ->
            case dropZeros fraction of
                "" ->
                    whole

                kept ->
                    whole ++ mark ++ kept

        _ ->
            decimal preferences places n


decimalMark : Preferences -> String
decimalMark preferences =
    case preferences.numberFormat of
        Preferences.CommaPeriod ->
            "."

        Preferences.PeriodComma ->
            ","

        Preferences.SpaceComma ->
            ","


{-| A file's size: "812 B", "4.7 GB", "61.2 GB".
-}
size : Preferences -> Int -> String
size preferences bytes =
    let
        pick value units =
            case units of
                [ unit ] ->
                    ( value, unit )

                unit :: larger ->
                    -- Moves up before rounding could show "1,000.0 MB".
                    if value >= 999.95 then
                        pick (value / 1000) larger

                    else
                        ( value, unit )

                [] ->
                    ( value, "" )
    in
    if bytes < 1000 then
        count preferences bytes ++ " B"

    else
        let
            ( value, unit ) =
                pick (toFloat bytes / 1000) [ "kB", "MB", "GB", "TB", "PB" ]
        in
        decimal preferences 1 value ++ " " ++ unit


{-| A running time, from milliseconds: "2h 35m", "42m 10s", "38s". Seconds
are left out once there are hours.
-}
duration : Int -> String
duration ms =
    let
        seconds =
            max 0 ms // 1000

        hours =
            seconds // 3600

        minutes =
            modBy 60 (seconds // 60)
    in
    if hours > 0 then
        String.fromInt hours ++ "h " ++ String.fromInt minutes ++ "m"

    else if minutes > 0 then
        String.fromInt minutes ++ "m " ++ String.fromInt (modBy 60 seconds) ++ "s"

    else
        String.fromInt seconds ++ "s"


{-| A long running time, such as a library's: "188d 4h" once it's a day or
more, otherwise as `duration`.
-}
runningTime : Preferences -> Int -> String
runningTime preferences ms =
    let
        hours =
            max 0 ms // 3600000
    in
    if hours >= 24 then
        count preferences (hours // 24) ++ "d " ++ String.fromInt (modBy 24 hours) ++ "h"

    else
        duration ms


{-| From bits per second: "640 kb/s", "24.3 Mb/s".
-}
bitRate : Preferences -> Int -> String
bitRate preferences bps =
    let
        kilobits =
            round (toFloat bps / 1000)
    in
    if kilobits >= 1000 then
        decimal preferences 1 (toFloat bps / 1000000) ++ " Mb/s"

    else
        count preferences kilobits ++ " kb/s"


{-| From hertz: "48 kHz", "44.1 kHz".
-}
sampleRate : Preferences -> Int -> String
sampleRate preferences hz =
    trimmed preferences 1 (toFloat hz / 1000) ++ " kHz"


{-| Frames per second: "23.976 fps", "24 fps", "29.97 fps".
-}
frameRate : Preferences -> Float -> String
frameRate preferences fps =
    trimmed preferences 3 fps ++ " fps"
