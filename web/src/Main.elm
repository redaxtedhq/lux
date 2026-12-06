module Main exposing (main)

import Api
import Browser
import Browser.Navigation as Navigation
import Html exposing (Html, h1, p, text)
import Html.Attributes exposing (class)
import Http
import Route exposing (Route)
import Ui.Shell
import Url exposing (Url)


main : Program () Model Msg
main =
    Browser.application
        { init = init
        , view = view
        , update = update
        , subscriptions = \_ -> Sub.none
        , onUrlRequest = LinkClicked
        , onUrlChange = UrlChanged
        }



-- MODEL


type alias Model =
    { key : Navigation.Key
    , route : Maybe Route
    , build : Maybe Api.Build
    }


init : () -> Url -> Navigation.Key -> ( Model, Cmd Msg )
init () url key =
    ( { key = key
      , route = Route.fromUrl url
      , build = Nothing
      }
    , Api.getBuild GotBuild
    )



-- UPDATE


type Msg
    = LinkClicked Browser.UrlRequest
    | UrlChanged Url
    | GotBuild (Result Http.Error Api.Build)


update : Msg -> Model -> ( Model, Cmd Msg )
update msg model =
    case msg of
        LinkClicked (Browser.Internal url) ->
            ( model, Navigation.pushUrl model.key (Url.toString url) )

        LinkClicked (Browser.External href) ->
            ( model, Navigation.load href )

        UrlChanged url ->
            ( { model | route = Route.fromUrl url }, Cmd.none )

        GotBuild result ->
            -- The build is a nicety in the sidebar; without it there's simply
            -- nothing to show.
            ( { model | build = Result.toMaybe result }, Cmd.none )



-- VIEW


view : Model -> Browser.Document Msg
view model =
    let
        ( title, content ) =
            page model.route
    in
    { title = title ++ " · Lūx"
    , body = [ Ui.Shell.view { route = model.route, build = model.build } content ]
    }


page : Maybe Route -> ( String, List (Html msg) )
page route =
    case route of
        Just Route.Dashboard ->
            placeholder "Dashboard"

        Just Route.Libraries ->
            placeholder "Libraries"

        Just Route.Audits ->
            placeholder "Audits"

        Just Route.History ->
            placeholder "History"

        Just Route.Settings ->
            placeholder "Settings"

        Nothing ->
            ( "Not found"
            , [ pageTitle "Page not found"
              , p [ class "mt-2 text-gray-500" ] [ text "There's nothing at this address." ]
              ]
            )


placeholder : String -> ( String, List (Html msg) )
placeholder title =
    ( title
    , [ pageTitle title
      , p [ class "mt-2 text-gray-500" ] [ text "Coming soon." ]
      ]
    )


pageTitle : String -> Html msg
pageTitle title =
    h1 [ class "text-3xl font-bold tracking-tight text-gray-900" ] [ text title ]
