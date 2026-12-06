module Route exposing (Route(..), fromUrl, href, toPath)

{-| The pages of the app and the URLs they live at.
-}

import Html
import Html.Attributes
import Url exposing (Url)
import Url.Parser as Parser exposing (Parser, s, top)


type Route
    = Dashboard
    | Libraries
    | Audits
    | History
    | Settings


fromUrl : Url -> Maybe Route
fromUrl =
    Parser.parse parser


parser : Parser (Route -> a) a
parser =
    Parser.oneOf
        [ Parser.map Dashboard top
        , Parser.map Libraries (s "libraries")
        , Parser.map Audits (s "audits")
        , Parser.map History (s "history")
        , Parser.map Settings (s "settings")
        ]


toPath : Route -> String
toPath route =
    case route of
        Dashboard ->
            "/"

        Libraries ->
            "/libraries"

        Audits ->
            "/audits"

        History ->
            "/history"

        Settings ->
            "/settings"


href : Route -> Html.Attribute msg
href =
    Html.Attributes.href << toPath
