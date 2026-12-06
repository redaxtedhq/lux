module Page.Settings exposing (Model, Msg, Zones, init, update, view)

{-| Settings: how dates, times and numbers are shown, and a backup of the
database.

The page loads the preferences itself rather than trusting `Main`'s copy,
which may still be the defaults, so saving can't overwrite what the server
has with them. Once saved, they go back to `Main`, which formats with them.

-}

import Api
import Api.Preferences as Preferences exposing (DateFormat(..), NumberFormat(..), Preferences, TimeFormat(..))
import Dict
import Format
import Html exposing (Html, a, div, form, h2, p, text)
import Html.Attributes exposing (attribute, class, disabled, href, type_)
import Html.Events exposing (onClick, onSubmit)
import Remote exposing (Remote(..))
import Task
import Time
import Ui.Button as Button
import Ui.Field as Field
import Ui.Page



-- MODEL


{-| The time zones the browser knows, and the one it's in.
-}
type alias Zones =
    { available : List String
    , browser : String
    }


type alias Model =
    { zones : Zones

    -- What the server has.
    , saved : Remote Preferences

    -- What's chosen in the form.
    , form : Preferences
    , saving : Bool

    -- How the last save went, until the form changes.
    , outcome : Maybe (Result Api.Error ())

    -- For the example of how times will look.
    , now : Maybe Time.Posix
    }


init : Zones -> ( Model, Cmd Msg )
init zones =
    ( { zones = zones
      , saved = Loading
      , form = Preferences.defaults
      , saving = False
      , outcome = Nothing
      , now = Nothing
      }
    , Cmd.batch
        [ Preferences.get GotPreferences
        , Task.perform GotNow Time.now
        ]
    )



-- UPDATE


type Msg
    = GotPreferences (Result Api.Error Preferences)
    | GotNow Time.Posix
    | ReloadClicked
    | Changed Preferences
    | SaveClicked
    | GotSaved (Result Api.Error Preferences)


{-| The preferences, when they've just been saved.
-}
update : Msg -> Model -> ( Model, Cmd Msg, Maybe Preferences )
update msg model =
    case msg of
        GotPreferences result ->
            ( { model
                | saved = Remote.fromResult result
                , form = Result.withDefault model.form result
              }
            , Cmd.none
            , Nothing
            )

        GotNow now ->
            ( { model | now = Just now }, Cmd.none, Nothing )

        ReloadClicked ->
            ( { model | saved = Loading }, Preferences.get GotPreferences, Nothing )

        Changed form ->
            ( { model | form = form, outcome = Nothing }, Cmd.none, Nothing )

        SaveClicked ->
            if model.saving then
                ( model, Cmd.none, Nothing )

            else
                ( { model | saving = True, outcome = Nothing }, Preferences.save model.form GotSaved, Nothing )

        GotSaved (Ok saved) ->
            ( { model | saving = False, saved = Loaded saved, form = saved, outcome = Just (Ok ()) }
            , Cmd.none
            , Just saved
            )

        GotSaved (Err error) ->
            ( { model | saving = False, outcome = Just (Err error) }, Cmd.none, Nothing )



-- VIEW


view : Model -> Html Msg
view model =
    div []
        [ Ui.Page.header
            { title = "Settings"
            , description = Nothing
            , actions = []
            }
        , div [ class "mt-8 max-w-2xl space-y-10" ]
            [ section "Dates, times and numbers"
                "How the app shows them. Times are in the zone chosen here."
                [ viewPreferences model ]
            , section "Backup"
                "A copy of the database: the libraries, every file's probe, the history and these settings."
                [ viewBackup ]
            ]
        ]


section : String -> String -> List (Html msg) -> Html msg
section title description content =
    Html.section [ class "rounded-lg bg-white px-6 py-5 shadow-xs ring-1 ring-gray-900/5" ]
        (h2 [ class "text-base/7 font-semibold text-gray-900" ] [ text title ]
            :: p [ class "mt-1 text-sm text-gray-500" ] [ text description ]
            :: content
        )


viewPreferences : Model -> Html Msg
viewPreferences model =
    case model.saved of
        Loading ->
            p [ class "mt-6 text-sm text-gray-500" ] [ text "Loading the settings…" ]

        Failed error ->
            div [ class "mt-6" ]
                [ Ui.Page.errorBanner ("Couldn't load the settings: " ++ Api.describeError error)
                    [ Button.view Button.Secondary [ onClick ReloadClicked ] "Try again" ]
                ]

        Loaded saved ->
            viewForm model saved


viewForm : Model -> Preferences -> Html Msg
viewForm model saved =
    let
        current =
            model.form

        fieldErrors =
            case model.outcome of
                Just (Err (Api.Rejected problem)) ->
                    problem.fields

                _ ->
                    Dict.empty
    in
    form [ class "mt-6 space-y-6", onSubmit SaveClicked ]
        [ Field.select
            { id = "date-format"
            , label = "Dates"
            , value = Preferences.dateFormatToString current.dateFormat
            , options = List.map (\format -> ( Preferences.dateFormatToString format, dateExample format )) Preferences.dateFormats
            , help = Nothing
            , error = Nothing
            , onChange = \value -> Changed { current | dateFormat = pick Preferences.dateFormatToString Preferences.dateFormats current.dateFormat value }
            }
        , Field.select
            { id = "time-format"
            , label = "Times"
            , value = Preferences.timeFormatToString current.timeFormat
            , options = List.map (\format -> ( Preferences.timeFormatToString format, timeExample format )) Preferences.timeFormats
            , help = Nothing
            , error = Nothing
            , onChange = \value -> Changed { current | timeFormat = pick Preferences.timeFormatToString Preferences.timeFormats current.timeFormat value }
            }
        , Field.select
            { id = "number-format"
            , label = "Numbers"
            , value = Preferences.numberFormatToString current.numberFormat
            , options = List.map (\format -> ( Preferences.numberFormatToString format, numberExample format )) Preferences.numberFormats
            , help = Nothing
            , error = Nothing
            , onChange = \value -> Changed { current | numberFormat = pick Preferences.numberFormatToString Preferences.numberFormats current.numberFormat value }
            }
        , Field.select
            { id = "time-zone"
            , label = "Time zone"
            , value = Maybe.withDefault "" current.timeZone
            , options = ( "", "This browser's (" ++ model.zones.browser ++ ")" ) :: List.map (\zone -> ( zone, zone )) (zoneChoices model.zones current)
            , help = Nothing
            , error = Dict.get "timeZone" fieldErrors
            , onChange =
                \value ->
                    Changed
                        { current
                            | timeZone =
                                if value == "" then
                                    Nothing

                                else
                                    Just value
                        }
            }
        , case model.now of
            Just now ->
                p [ class "text-sm text-gray-500" ]
                    [ text "Now is shown as "
                    , Html.span [ class "font-medium text-gray-900" ] [ Format.dateTime current now ]
                    , text "."
                    ]

            Nothing ->
                text ""
        , case model.outcome of
            Just (Err error) ->
                if Dict.isEmpty fieldErrors then
                    Ui.Page.errorBanner ("Couldn't save the settings: " ++ Api.describeError error) []

                else
                    text ""

            _ ->
                text ""
        , div [ class "flex items-center gap-x-4" ]
            [ Button.view Button.Primary
                [ type_ "submit", disabled (model.saving || current == saved) ]
                (if model.saving then
                    "Saving…"

                 else
                    "Save"
                )
            , if model.outcome == Just (Ok ()) then
                p [ attribute "role" "status", class "text-sm text-gray-500" ] [ text "Saved." ]

              else
                text ""
            ]
        ]


viewBackup : Html msg
viewBackup =
    div [ class "mt-6 space-y-4" ]
        [ -- `download` keeps the app from handling the link itself, and the
          -- server names the file.
          a
            [ href "/api/backup"
            , attribute "download" ""
            , class "inline-flex items-center gap-x-1.5 rounded-md bg-white px-3 py-2 text-sm font-semibold text-gray-900 shadow-xs ring-1 ring-gray-300 ring-inset hover:bg-gray-50"
            ]
            [ text "Download a backup" ]
        , p [ class "text-sm text-gray-500" ]
            [ text "To restore one, stop Lūx, put the file where the database is (LUX_DATABASE_PATH), delete the -wal and -shm files beside it if there are any, and start Lūx again." ]
        ]


{-| The browser's zones, with the chosen one if the browser doesn't know it.
-}
zoneChoices : Zones -> Preferences -> List String
zoneChoices zones preferences =
    case preferences.timeZone of
        Just zone ->
            if List.member zone zones.available then
                zones.available

            else
                zone :: zones.available

        Nothing ->
            zones.available


pick : (a -> String) -> List a -> a -> String -> a
pick toString values fallback value =
    List.filter (\candidate -> toString candidate == value) values
        |> List.head
        |> Maybe.withDefault fallback


dateExample : DateFormat -> String
dateExample format =
    case format of
        MonthDayYear ->
            "Dec 6, 2026"

        DayMonthYear ->
            "6 Dec 2026"

        YearMonthDay ->
            "2026-12-06"


timeExample : TimeFormat -> String
timeExample format =
    case format of
        TwentyFourHour ->
            "14:05"

        TwelveHour ->
            "2:05 PM"


numberExample : NumberFormat -> String
numberExample format =
    case format of
        CommaPeriod ->
            "1,234,567"

        PeriodComma ->
            "1.234.567"

        SpaceComma ->
            "1 234 567"
