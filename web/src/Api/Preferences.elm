module Api.Preferences exposing
    ( Preferences, DateFormat(..), TimeFormat(..), NumberFormat(..), defaults
    , dateFormats, timeFormats, numberFormats
    , dateFormatToString, timeFormatToString, numberFormatToString
    , decoder, encode
    , get, save
    )

{-| How the app shows dates, times and numbers. The server keeps them; the
browser formats with them.

@docs Preferences, DateFormat, TimeFormat, NumberFormat, defaults
@docs dateFormats, timeFormats, numberFormats
@docs dateFormatToString, timeFormatToString, numberFormatToString
@docs decoder, encode
@docs get, save

-}

import Api
import Json.Decode as Decode exposing (Decoder)
import Json.Encode as Encode


type alias Preferences =
    { dateFormat : DateFormat
    , timeFormat : TimeFormat
    , numberFormat : NumberFormat

    -- An IANA name ("Europe/Berlin"), or `Nothing` for the browser's zone.
    , timeZone : Maybe String
    }


{-| "Dec 6, 2026", "6 Dec 2026" or "2026-12-06".
-}
type DateFormat
    = MonthDayYear
    | DayMonthYear
    | YearMonthDay


{-| "14:05" or "2:05 PM".
-}
type TimeFormat
    = TwentyFourHour
    | TwelveHour


{-| The thousands and decimal separators: "1,234.5", "1.234,5" or "1 234,5".
-}
type NumberFormat
    = CommaPeriod
    | PeriodComma
    | SpaceComma


{-| What the server starts with, and what's shown until it has answered.
-}
defaults : Preferences
defaults =
    { dateFormat = MonthDayYear
    , timeFormat = TwentyFourHour
    , numberFormat = CommaPeriod
    , timeZone = Nothing
    }


dateFormats : List DateFormat
dateFormats =
    [ MonthDayYear, DayMonthYear, YearMonthDay ]


timeFormats : List TimeFormat
timeFormats =
    [ TwentyFourHour, TwelveHour ]


numberFormats : List NumberFormat
numberFormats =
    [ CommaPeriod, PeriodComma, SpaceComma ]


{-| The API's value, which is also what `<lux-time>` reads.
-}
dateFormatToString : DateFormat -> String
dateFormatToString format =
    case format of
        MonthDayYear ->
            "month_day_year"

        DayMonthYear ->
            "day_month_year"

        YearMonthDay ->
            "year_month_day"


timeFormatToString : TimeFormat -> String
timeFormatToString format =
    case format of
        TwentyFourHour ->
            "twenty_four_hour"

        TwelveHour ->
            "twelve_hour"


numberFormatToString : NumberFormat -> String
numberFormatToString format =
    case format of
        CommaPeriod ->
            "comma_period"

        PeriodComma ->
            "period_comma"

        SpaceComma ->
            "space_comma"



-- JSON


decoder : Decoder Preferences
decoder =
    Decode.map4 Preferences
        (Decode.field "dateFormat" (enum dateFormatToString dateFormats))
        (Decode.field "timeFormat" (enum timeFormatToString timeFormats))
        (Decode.field "numberFormat" (enum numberFormatToString numberFormats))
        (Decode.field "timeZone" (Decode.nullable Decode.string))


encode : Preferences -> Encode.Value
encode preferences =
    Encode.object
        [ ( "dateFormat", Encode.string (dateFormatToString preferences.dateFormat) )
        , ( "timeFormat", Encode.string (timeFormatToString preferences.timeFormat) )
        , ( "numberFormat", Encode.string (numberFormatToString preferences.numberFormat) )
        , ( "timeZone", Maybe.withDefault Encode.null (Maybe.map Encode.string preferences.timeZone) )
        ]


enum : (a -> String) -> List a -> Decoder a
enum toString values =
    Decode.string
        |> Decode.andThen
            (\text ->
                case List.filter (\value -> toString value == text) values of
                    value :: _ ->
                        Decode.succeed value

                    [] ->
                        Decode.fail ("unknown value " ++ text)
            )



-- REQUESTS


get : (Result Api.Error Preferences -> msg) -> Cmd msg
get toMsg =
    Api.get "/preferences" (Api.expectJson toMsg decoder)


{-| Replaces them all. The server answers with what it saved.
-}
save : Preferences -> (Result Api.Error Preferences -> msg) -> Cmd msg
save preferences toMsg =
    Api.put "/preferences" (encode preferences) (Api.expectJson toMsg decoder)
