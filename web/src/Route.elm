module Route exposing (MediaQuery, Navigation(..), Route(..), fromUrl, history, href, mediaFiles, section, toPath)

{-| The pages of the app and the URLs they live at.
-}

import Api.Library as Library
import Api.MediaFile as MediaFile
import Dict
import Html
import Html.Attributes
import Url exposing (Url)
import Url.Builder
import Url.Parser as Parser exposing ((</>), (<?>), Parser, s, top)
import Url.Parser.Query as Query


type Route
    = Dashboard
    | Libraries
      -- The media files, a page at a time, maybe searched or filtered:
      -- `/media?q=dune&library=…&probeFailed=true&page=2`.
    | MediaFiles MediaQuery
    | MediaFile MediaFile.Id
    | Audits
      -- One audit's findings: `/audits/dv-profile-5?page=2`. `page` counts
      -- from 1.
    | Audit { slug : String, page : Int }
      -- The scans and audit runs, newest first: `/history?page=2`.
    | History { page : Int }
    | Settings


{-| What the media files page shows, all of it in the URL, so that Back
returns to the previous search.
-}
type alias MediaQuery =
    { filter : MediaFile.Filter
    , page : Int
    }


{-| Every media file, from the first page.
-}
mediaFiles : Route
mediaFiles =
    MediaFiles { filter = MediaFile.noFilter, page = 1 }


{-| A page asking `Main` to go somewhere (only `Main` can): `Push` adds an
entry to the browser's history, `Replace` changes the current one, so that
Back skips it.
-}
type Navigation
    = Push Route
    | Replace Route


{-| The latest scans and audit runs.
-}
history : Route
history =
    History { page = 1 }


fromUrl : Url -> Maybe Route
fromUrl =
    Parser.parse parser


parser : Parser (Route -> a) a
parser =
    Parser.oneOf
        [ Parser.map Dashboard top
        , Parser.map Libraries (s "libraries")
        , Parser.map MediaFiles (s "media" <?> mediaQuery)
        , Parser.map (MediaFile << MediaFile.idFromUrl) (s "media" </> Parser.string)
        , Parser.map Audits (s "audits")
        , Parser.map (\slug page -> Audit { slug = slug, page = pageNumber page })
            (s "audits" </> Parser.string <?> Query.int "page")
        , Parser.map (\page -> History { page = pageNumber page }) (s "history" <?> Query.int "page")
        , Parser.map Settings (s "settings")
        ]


mediaQuery : Query.Parser MediaQuery
mediaQuery =
    Query.map4
        (\text library probeFailed page ->
            { filter =
                { text = String.trim (Maybe.withDefault "" text)
                , libraryId =
                    library
                        |> Maybe.andThen nonBlank
                        |> Maybe.map Library.idFromUrl
                , probeFailed = probeFailed
                }
            , page = pageNumber page
            }
        )
        (Query.string "q")
        (Query.string "library")
        (Query.enum "probeFailed" (Dict.fromList [ ( "true", True ), ( "false", False ) ]))
        (Query.int "page")


nonBlank : String -> Maybe String
nonBlank string =
    if String.isEmpty (String.trim string) then
        Nothing

    else
        Just string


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

        MediaFiles { filter, page } ->
            Url.Builder.absolute [ "media" ]
                (List.filterMap identity
                    [ nonBlank filter.text |> Maybe.map (String.trim >> Url.Builder.string "q")
                    , filter.libraryId |> Maybe.map (Library.idToString >> Url.Builder.string "library")
                    , filter.probeFailed
                        |> Maybe.map
                            (\failed ->
                                Url.Builder.string "probeFailed"
                                    (if failed then
                                        "true"

                                     else
                                        "false"
                                    )
                            )
                    , pageParameter page
                    ]
                )

        MediaFile id ->
            Url.Builder.absolute [ "media", MediaFile.idToString id ] []

        Audits ->
            "/audits"

        Audit { slug, page } ->
            Url.Builder.absolute [ "audits", slug ] (List.filterMap identity [ pageParameter page ])

        History { page } ->
            Url.Builder.absolute [ "history" ] (List.filterMap identity [ pageParameter page ])

        Settings ->
            "/settings"


pageParameter : Int -> Maybe Url.Builder.QueryParameter
pageParameter page =
    if page > 1 then
        Just (Url.Builder.int "page" page)

    else
        Nothing


href : Route -> Html.Attribute msg
href =
    Html.Attributes.href << toPath


{-| The navigation entry a route belongs to: an audit's page is under Audits,
and a file's under the media files.
-}
section : Route -> Route
section route =
    case route of
        Audit _ ->
            Audits

        MediaFiles _ ->
            mediaFiles

        MediaFile _ ->
            mediaFiles

        History _ ->
            history

        _ ->
            route
