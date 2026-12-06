module Main exposing (main)

import Api
import Browser
import Browser.Navigation as Navigation
import Html exposing (Html, p, text)
import Html.Attributes exposing (class)
import Page.Libraries
import Route exposing (Route)
import Task
import Time
import Ui.Page
import Ui.Shell
import Url exposing (Url)


main : Program () Model Msg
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

    -- Times are shown in the browser's zone. UTC until it's known, which is
    -- before anything has loaded.
    , zone : Time.Zone
    }


{-| The current page's own state, for the pages that have any.
-}
type Page
    = Libraries Page.Libraries.Model
    | Static


init : () -> Url -> Navigation.Key -> ( Model, Cmd Msg )
init () url key =
    let
        route =
            Route.fromUrl url

        ( page, pageCmd ) =
            initPage route
    in
    ( { key = key
      , route = route
      , page = page
      , build = Nothing
      , zone = Time.utc
      }
    , Cmd.batch
        [ pageCmd
        , Api.getBuild GotBuild
        , Task.perform GotZone Time.here
        ]
    )


initPage : Maybe Route -> ( Page, Cmd Msg )
initPage route =
    case route of
        Just Route.Libraries ->
            Page.Libraries.init |> wrap Libraries LibrariesMsg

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
    | GotZone Time.Zone
    | LibrariesMsg Page.Libraries.Msg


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
            if route == model.route then
                -- Same page (a query or fragment changed): keep its state.
                ( model, Cmd.none )

            else
                let
                    ( page, cmd ) =
                        initPage route
                in
                ( { model | route = route, page = page }, cmd )

        ( GotBuild result, _ ) ->
            -- The build is a nicety in the sidebar; without it there's simply
            -- nothing to show.
            ( { model | build = Result.toMaybe result }, Cmd.none )

        ( GotZone zone, _ ) ->
            ( { model | zone = zone }, Cmd.none )

        ( LibrariesMsg pageMsg, Libraries pageModel ) ->
            Page.Libraries.update pageMsg pageModel
                |> wrap Libraries LibrariesMsg
                |> Tuple.mapFirst (\page -> { model | page = page })

        ( LibrariesMsg _, _ ) ->
            -- A response for a page that has since been left.
            ( model, Cmd.none )


subscriptions : Model -> Sub Msg
subscriptions model =
    case model.page of
        Libraries page ->
            Sub.map LibrariesMsg (Page.Libraries.subscriptions page)

        Static ->
            Sub.none



-- VIEW


view : Model -> Browser.Document Msg
view model =
    let
        ( title, content ) =
            viewPage model
    in
    { title = title ++ " · Lūx"
    , body = [ Ui.Shell.view { route = model.route, build = model.build } content ]
    }


viewPage : Model -> ( String, List (Html Msg) )
viewPage model =
    case ( model.route, model.page ) of
        ( Just Route.Libraries, Libraries page ) ->
            ( "Libraries", [ Page.Libraries.view model.zone page |> Html.map LibrariesMsg ] )

        ( Just Route.Dashboard, _ ) ->
            placeholder "Dashboard"

        ( Just Route.Audits, _ ) ->
            placeholder "Audits"

        ( Just Route.History, _ ) ->
            placeholder "History"

        ( Just Route.Settings, _ ) ->
            placeholder "Settings"

        ( Just Route.Libraries, Static ) ->
            -- Can't happen: the route and the page change together.
            placeholder "Libraries"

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
