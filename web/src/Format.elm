module Format exposing (count, date, dateTime)

{-| Values formatted for display, the way the user's preferences say.

Times are formatted by the browser, by the `<lux-time>` element in
`main.js`: it knows each time zone's rules, so a summer date shows summer
time even in winter, which a fixed offset from Elm's `Time.here` can't.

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
