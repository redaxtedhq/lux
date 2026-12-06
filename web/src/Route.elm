module Route exposing (Route(..), fromUrl, href, section, toPath)

{-| The pages of the app and the URLs they live at.
-}

import Html
import Html.Attributes
import Url exposing (Url)
import Url.Builder
import Url.Parser as Parser exposing ((</>), (<?>), Parser, s, top)
import Url.Parser.Query as Query


type Route
    = Dashboard
    | Libraries
    | Audits
      -- One audit's findings: `/audits/dv-profile-5?page=2`. `page` counts
      -- from 1.
    | Audit { slug : String, page : Int }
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
        , Parser.map (\slug page -> Audit { slug = slug, page = pageNumber page })
            (s "audits" </> Parser.string <?> Query.int "page")
        , Parser.map History (s "history")
        , Parser.map Settings (s "settings")
        ]


{-| A missing or nonsensical page number is the first page.
-}
pageNumber : Maybe Int -> Int
pageNumber page =
    max 1 (Maybe.withDefault 1 page)


toPath : Route -> String
toPath route =
    case route of
        Dashboard ->
            "/"

        Libraries ->
            "/libraries"

        Audits ->
            "/audits"

        Audit { slug, page } ->
            Url.Builder.absolute [ "audits", slug ]
                (if page > 1 then
                    [ Url.Builder.int "page" page ]

                 else
                    []
                )

        History ->
            "/history"

        Settings ->
            "/settings"


href : Route -> Html.Attribute msg
href =
    Html.Attributes.href << toPath


{-| The navigation entry a route belongs to: an audit's page is under Audits.
-}
section : Route -> Route
section route =
    case route of
        Audit _ ->
            Audits

        _ ->
            route
