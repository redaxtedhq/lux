module Main exposing (main)

import Api
import Api.Preferences as Preferences exposing (Preferences)
import Browser
import Browser.Navigation as Navigation
import EventStream
import Html exposing (Html, p, text)
import Html.Attributes exposing (class)
import Json.Decode as Decode exposing (Decoder)
import Page.Audit
import Page.Audits
import Page.Dashboard
import Page.History
import Page.Libraries
import Page.MediaFile
import Page.MediaFiles
import Page.Settings
import Route exposing (Route)
import SearchPalette
import Ui.Page
import Ui.Shell
import Url exposing (Url)


{-| From `main.ts`: `{ timeZones, browserTimeZone, searchShortcut }`, the
time zones the browser knows, the one it's in, and the search palette's
shortcut as the platform writes it ("⌘K", "Ctrl K").
-}
main : Program Decode.Value Model Msg
main =
    Browser.application
        { init = init
        , view = view
        , update = update
        , subscriptions = subscriptions
        , onUrlRequest = LinkClicked
        , onUrlChange = UrlChanged
        }



-- MODEL


type alias Model =
    { key : Navigation.Key
    , route : Maybe Route
    , page : Page
    , build : Maybe Api.Build

    -- How dates, times and numbers are shown. The defaults until the
    -- server's have loaded, which is before anything else has.
    , preferences : Preferences
    , zones : Page.Settings.Zones

    -- Counts the saves of the preferences. Only the latest one's answer is
    -- taken, and once there's been one, the startup read is stale.
    , preferenceSaves : Int

    -- Counts the pages entered. A page's messages carry the visit they
    -- belong to, and those of an earlier visit are dropped: a response that
    -- arrives after the user left and came back is for a page that's gone.
    , visits : Int

    -- Whether the server's event stream is open. Pages listen to it
    -- themselves; this is for saying when live updates have stopped.
    , stream : Stream

    -- Over whatever page is shown, when it's open.
    , palette : SearchPalette.Model
    , searchShortcut : String
    }


type Stream
    = Connecting
    | Open
    | Lost


{-| The current page's own state, for the pages that have any.
-}
type Page
    = Dashboard Page.Dashboard.Model
    | Libraries Page.Libraries.Model
    | MediaFiles Page.MediaFiles.Model
    | MediaFile Page.MediaFile.Model
    | Audits Page.Audits.Model
    | Audit Page.Audit.Model
    | History Page.History.Model
    | Settings Page.Settings.Model
    | Static


init : Decode.Value -> Url -> Navigation.Key -> ( Model, Cmd Msg )
init flags url key =
    let
        route =
            Route.fromUrl url

        zones =
            Decode.decodeValue zonesDecoder flags
                |> Result.withDefault { available = [ "UTC" ], browser = "UTC" }

        ( page, pageCmd ) =
            initPage zones 0 route
    in
    ( { key = key
      , route = route
      , page = page
      , build = Nothing
      , preferences = Preferences.defaults
      , zones = zones
      , preferenceSaves = 0
      , visits = 0
      , stream = Connecting
      , palette = SearchPalette.closed
      , searchShortcut =
            Decode.decodeValue (Decode.field "searchShortcut" Decode.string) flags
                |> Result.withDefault "Ctrl K"
      }
    , Cmd.batch
        [ pageCmd
        , Api.getBuild GotBuild
        , Preferences.get GotPreferences
        ]
    )


zonesDecoder : Decoder Page.Settings.Zones
zonesDecoder =
    Decode.map2 Page.Settings.Zones
        (Decode.field "timeZones" (Decode.list Decode.string))
        (Decode.field "browserTimeZone" Decode.string)


initPage : Page.Settings.Zones -> Int -> Maybe Route -> ( Page, Cmd Msg )
initPage zones visit route =
    case route of
        Just Route.Dashboard ->
            Page.Dashboard.init |> wrap Dashboard (DashboardMsg visit)

        Just Route.Libraries ->
            Page.Libraries.init |> wrap Libraries (LibrariesMsg visit)

        Just (Route.MediaFiles query) ->
            Page.MediaFiles.init query |> wrap MediaFiles (MediaFilesMsg visit)

        Just (Route.MediaFile id) ->
            Page.MediaFile.init id |> wrap MediaFile (MediaFileMsg visit)

        Just Route.Audits ->
            Page.Audits.init |> wrap Audits (AuditsMsg visit)

        Just (Route.Audit audit) ->
            Page.Audit.init audit |> wrap Audit (AuditMsg visit)

        Just (Route.History { page }) ->
            Page.History.init page |> wrap History (HistoryMsg visit)

        Just Route.Settings ->
            Page.Settings.init zones |> wrap Settings (SettingsMsg visit)

        _ ->
            ( Static, Cmd.none )


wrap : (model -> Page) -> (msg -> Msg) -> ( model, Cmd msg ) -> ( Page, Cmd Msg )
wrap toPage toMsg ( model, cmd ) =
    ( toPage model, Cmd.map toMsg cmd )



-- UPDATE


type Msg
    = LinkClicked Browser.UrlRequest
    | UrlChanged Url
    | GotBuild (Result Api.Error Api.Build)
    | GotPreferences (Result Api.Error Preferences)
      -- With the save they answer.
    | PreferencesSaved Int (Result Api.Error Preferences)
    | StreamUpdated EventStream.Message
    | PaletteMsg SearchPalette.Msg
      -- With the visit they belong to.
    | DashboardMsg Int Page.Dashboard.Msg
    | LibrariesMsg Int Page.Libraries.Msg
    | MediaFilesMsg Int Page.MediaFiles.Msg
    | MediaFileMsg Int Page.MediaFile.Msg
    | AuditsMsg Int Page.Audits.Msg
    | AuditMsg Int Page.Audit.Msg
    | HistoryMsg Int Page.History.Msg
    | SettingsMsg Int Page.Settings.Msg


update : Msg -> Model -> ( Model, Cmd Msg )
update msg model =
    case ( msg, model.page ) of
        ( LinkClicked (Browser.Internal url), _ ) ->
            ( model, Navigation.pushUrl model.key (Url.toString url) )

        ( LinkClicked (Browser.External href), _ ) ->
            ( model, Navigation.load href )

        ( UrlChanged url, _ ) ->
            let
                route =
                    Route.fromUrl url
            in
            -- Wherever the user went, the palette's job is done.
            Tuple.mapFirst (\changed -> { changed | palette = SearchPalette.close changed.palette }) <|
                case ( model.route, route, model.page ) of
                    ( Just (Route.Audit before), Just (Route.Audit after), Audit page ) ->
                        if before.slug == after.slug then
                            -- Another page of the same findings.
                            Page.Audit.goTo after.page page
                                |> wrap Audit (AuditMsg model.visits)
                                |> Tuple.mapFirst (\audit -> { model | route = route, page = audit })

                        else
                            enter route model

                    ( Just (Route.History _), Just (Route.History after), History page ) ->
                        -- Another page of the history.
                        Page.History.goTo after.page page
                            |> wrap History (HistoryMsg model.visits)
                            |> Tuple.mapFirst (\history -> { model | route = route, page = history })

                    ( Just (Route.MediaFiles _), Just (Route.MediaFiles after), MediaFiles page ) ->
                        -- Another search, filter or page of the files.
                        Page.MediaFiles.changed after page
                            |> wrap MediaFiles (MediaFilesMsg model.visits)
                            |> Tuple.mapFirst (\files -> { model | route = route, page = files })

                    _ ->
                        if route == model.route then
                            -- Same page (a query or fragment changed): keep its state.
                            ( model, Cmd.none )

                        else
                            enter route model

        ( GotBuild result, _ ) ->
            -- The build is a nicety in the sidebar; without it there's simply
            -- nothing to show.
            ( { model | build = Result.toMaybe result }, Cmd.none )

        ( GotPreferences result, _ ) ->
            -- Without them, the defaults stand; the Settings page says why.
            -- A save since has the newer ones.
            if model.preferenceSaves == 0 then
                ( { model | preferences = Result.withDefault model.preferences result }, Cmd.none )

            else
                ( model, Cmd.none )

        ( PreferencesSaved save result, _ ) ->
            if save /= model.preferenceSaves then
                -- A later save's answer decides.
                ( model, Cmd.none )

            else
                ( { model
                    | preferences = Result.withDefault model.preferences result
                    , page =
                        case model.page of
                            Settings page ->
                                Settings (Page.Settings.saved result page)

                            other ->
                                other
                  }
                , Cmd.none
                )

        ( PaletteMsg paletteMsg, _ ) ->
            let
                ( palette, cmd, navigation ) =
                    SearchPalette.update paletteMsg model.palette
            in
            ( { model | palette = palette }
            , Cmd.batch [ Cmd.map PaletteMsg cmd, navigate model.key navigation ]
            )

        ( StreamUpdated EventStream.Opened, _ ) ->
            ( { model | stream = Open }, Cmd.none )

        ( StreamUpdated EventStream.Lost, _ ) ->
            ( { model | stream = Lost }, Cmd.none )

        ( StreamUpdated (EventStream.Received _), _ ) ->
            ( model, Cmd.none )

        ( DashboardMsg visit pageMsg, Dashboard pageModel ) ->
            ifCurrent visit model <|
                (Page.Dashboard.update pageMsg pageModel
                    |> wrap Dashboard (DashboardMsg visit)
                )

        ( HistoryMsg visit pageMsg, History pageModel ) ->
            ifCurrent visit model <|
                (Page.History.update pageMsg pageModel
                    |> wrap History (HistoryMsg visit)
                )

        ( LibrariesMsg visit pageMsg, Libraries pageModel ) ->
            ifCurrent visit model <|
                (Page.Libraries.update pageMsg pageModel
                    |> wrap Libraries (LibrariesMsg visit)
                )

        ( MediaFilesMsg visit pageMsg, MediaFiles pageModel ) ->
            if visit /= model.visits then
                ( model, Cmd.none )

            else
                let
                    ( page, cmd, navigation ) =
                        Page.MediaFiles.update pageMsg pageModel
                in
                ( { model | page = MediaFiles page }
                , Cmd.batch [ Cmd.map (MediaFilesMsg visit) cmd, navigate model.key navigation ]
                )

        ( MediaFileMsg visit pageMsg, MediaFile pageModel ) ->
            ifCurrent visit model <|
                (Page.MediaFile.update pageMsg pageModel
                    |> wrap MediaFile (MediaFileMsg visit)
                )

        ( AuditsMsg visit pageMsg, Audits pageModel ) ->
            ifCurrent visit model <|
                (Page.Audits.update pageMsg pageModel
                    |> wrap Audits (AuditsMsg visit)
                )

        ( AuditMsg visit pageMsg, Audit pageModel ) ->
            ifCurrent visit model <|
                (Page.Audit.update pageMsg pageModel
                    |> wrap Audit (AuditMsg visit)
                )

        ( SettingsMsg visit pageMsg, Settings pageModel ) ->
            if visit /= model.visits then
                ( model, Cmd.none )

            else
                let
                    ( page, cmd, toSave ) =
                        Page.Settings.update pageMsg pageModel

                    pageCmd =
                        Cmd.map (SettingsMsg visit) cmd
                in
                case toSave of
                    Just preferences ->
                        let
                            save =
                                model.preferenceSaves + 1
                        in
                        ( { model | page = Settings page, preferenceSaves = save }
                        , Cmd.batch [ pageCmd, Preferences.save preferences (PreferencesSaved save) ]
                        )

                    Nothing ->
                        ( { model | page = Settings page }, pageCmd )

        ( DashboardMsg _ _, _ ) ->
            ( model, Cmd.none )

        ( HistoryMsg _ _, _ ) ->
            ( model, Cmd.none )

        ( LibrariesMsg _ _, _ ) ->
            -- A response for a page that has since been left.
            ( model, Cmd.none )

        ( MediaFilesMsg _ _, _ ) ->
            ( model, Cmd.none )

        ( MediaFileMsg _ _, _ ) ->
            ( model, Cmd.none )

        ( AuditsMsg _ _, _ ) ->
            ( model, Cmd.none )

        ( AuditMsg _ _, _ ) ->
            ( model, Cmd.none )

        ( SettingsMsg _ _, _ ) ->
            ( model, Cmd.none )


{-| Goes where a page asked to.
-}
navigate : Navigation.Key -> Maybe Route.Navigation -> Cmd msg
navigate key navigation =
    case navigation of
        Just (Route.Push route) ->
            Navigation.pushUrl key (Route.toPath route)

        Just (Route.Replace route) ->
            Navigation.replaceUrl key (Route.toPath route)

        Nothing ->
            Cmd.none


{-| Applies a page's update, if its message is for the current visit.
-}
ifCurrent : Int -> Model -> ( Page, Cmd Msg ) -> ( Model, Cmd Msg )
ifCurrent visit model ( page, cmd ) =
    if visit == model.visits then
        ( { model | page = page }, cmd )

    else
        ( model, Cmd.none )


enter : Maybe Route -> Model -> ( Model, Cmd Msg )
enter route model =
    let
        visit =
            model.visits + 1

        ( page, cmd ) =
            initPage model.zones visit route
    in
    ( { model | route = route, page = page, visits = visit }, cmd )


subscriptions : Model -> Sub Msg
subscriptions model =
    Sub.batch
        [ EventStream.listen StreamUpdated
        , SearchPalette.subscriptions model.palette PaletteMsg
        , case model.page of
            Dashboard _ ->
                Sub.map (DashboardMsg model.visits) Page.Dashboard.subscriptions

            History _ ->
                Sub.map (HistoryMsg model.visits) Page.History.subscriptions

            Libraries _ ->
                Sub.map (LibrariesMsg model.visits) Page.Libraries.subscriptions

            MediaFiles _ ->
                Sub.map (MediaFilesMsg model.visits) Page.MediaFiles.subscriptions

            MediaFile _ ->
                Sub.map (MediaFileMsg model.visits) Page.MediaFile.subscriptions

            Audits _ ->
                Sub.map (AuditsMsg model.visits) Page.Audits.subscriptions

            Audit _ ->
                Sub.map (AuditMsg model.visits) Page.Audit.subscriptions

            Settings _ ->
                Sub.none

            Static ->
                Sub.none
        ]



-- VIEW


view : Model -> Browser.Document Msg
view model =
    let
        ( title, content ) =
            viewPage model
    in
    { title = title ++ " · Lūx"
    , body =
        [ Ui.Shell.view
            { route = model.route
            , build = model.build
            , isDisconnected = model.stream == Lost
            , onSearch = PaletteMsg SearchPalette.ShortcutPressed
            , searchShortcut = model.searchShortcut
            }
            content
        , SearchPalette.view model.preferences model.palette |> Html.map PaletteMsg
        ]
    }


viewPage : Model -> ( String, List (Html Msg) )
viewPage model =
    case ( model.route, model.page ) of
        ( Just Route.Libraries, Libraries page ) ->
            ( "Libraries", [ Page.Libraries.view model.preferences page |> Html.map (LibrariesMsg model.visits) ] )

        ( Just (Route.MediaFiles _), MediaFiles page ) ->
            ( "Media files", [ Page.MediaFiles.view model.preferences page |> Html.map (MediaFilesMsg model.visits) ] )

        ( Just (Route.MediaFile _), MediaFile page ) ->
            Page.MediaFile.view model.preferences page
                |> Tuple.mapSecond (\content -> [ Html.map (MediaFileMsg model.visits) content ])

        ( Just Route.Dashboard, Dashboard page ) ->
            ( "Dashboard", [ Page.Dashboard.view model.preferences page |> Html.map (DashboardMsg model.visits) ] )

        ( Just (Route.History _), History page ) ->
            ( "History", [ Page.History.view model.preferences page |> Html.map (HistoryMsg model.visits) ] )

        ( Just Route.Dashboard, _ ) ->
            placeholder "Dashboard"

        ( Just Route.Audits, Audits page ) ->
            ( "Audits", [ Page.Audits.view model.preferences page |> Html.map (AuditsMsg model.visits) ] )

        ( Just (Route.Audit _), Audit page ) ->
            Page.Audit.view model.preferences page
                |> Tuple.mapSecond (\content -> [ Html.map (AuditMsg model.visits) content ])

        ( Just (Route.History _), _ ) ->
            placeholder "History"

        ( Just Route.Settings, Settings page ) ->
            ( "Settings", [ Page.Settings.view page |> Html.map (SettingsMsg model.visits) ] )

        ( Just Route.Libraries, _ ) ->
            -- Can't happen: the route and the page change together.
            placeholder "Libraries"

        ( Just (Route.MediaFiles _), _ ) ->
            placeholder "Media files"

        ( Just (Route.MediaFile _), _ ) ->
            placeholder "Media file"

        ( Just Route.Audits, _ ) ->
            placeholder "Audits"

        ( Just (Route.Audit _), _ ) ->
            placeholder "Audit"

        ( Just Route.Settings, _ ) ->
            placeholder "Settings"

        ( Nothing, _ ) ->
            ( "Not found"
            , [ Ui.Page.header { title = "Page not found", description = Just "There's nothing at this address.", actions = [] } ]
            )


placeholder : String -> ( String, List (Html msg) )
placeholder title =
    ( title
    , [ Ui.Page.header { title = title, description = Nothing, actions = [] }
      , p [ class "mt-2 text-gray-500" ] [ text "Coming soon." ]
      ]
    )
