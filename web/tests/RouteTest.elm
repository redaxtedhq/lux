module RouteTest exposing (suite)

import Api.Library as Library
import Api.MediaFile as MediaFile
import Expect
import Route exposing (Route(..))
import Test exposing (Test, describe, test)
import Url


suite : Test
suite =
    describe "Route"
        [ describe "round trip"
            (List.map roundTrip
                [ Dashboard
                , Libraries
                , Route.mediaFiles
                , MediaFiles { filter = { text = "dune 2021", libraryId = Just movies, probeFailed = Just True }, page = 3 }
                , MediaFiles { filter = { text = "Amélie & co/?#", libraryId = Nothing, probeFailed = Just False }, page = 1 }
                , MediaFile (MediaFile.idFromUrl "01938f2d-0000-7000-8000-000000000002")
                , Audits
                , Audit { slug = "dv-profile-5", page = 1 }
                , Audit { slug = "dv-profile-5", page = 3 }
                , Route.history
                , History { page = 3 }
                , Settings
                ]
            )
        , test "unknown paths match no route" <|
            \_ -> parse "/nope" |> Expect.equal Nothing
        , test "query strings it doesn't take don't affect the route" <|
            \_ -> parse "/libraries?page=2" |> Expect.equal (Just Libraries)
        , test "history's first page has no page number, and a nonsensical one is the first" <|
            \_ ->
                ( Route.toPath Route.history, List.map parse [ "/history?page=0", "/history?page=x" ] )
                    |> Expect.equal ( "/history", [ Just Route.history, Just Route.history ] )
        , test "an audit's first page has no page number" <|
            \_ ->
                Route.toPath (Audit { slug = "dv-profile-5", page = 1 })
                    |> Expect.equal "/audits/dv-profile-5"
        , test "a missing or nonsensical page number is the first page" <|
            \_ ->
                List.map parse [ "/audits/dv-profile-5", "/audits/dv-profile-5?page=0", "/audits/dv-profile-5?page=x" ]
                    |> Expect.equal (List.repeat 3 (Just (Audit { slug = "dv-profile-5", page = 1 })))
        , test "the media files' first page, unfiltered, is a plain address" <|
            \_ -> Route.toPath Route.mediaFiles |> Expect.equal "/media"
        , test "a media query is in the URL" <|
            \_ ->
                Route.toPath (MediaFiles { filter = { text = "dune", libraryId = Just movies, probeFailed = Just True }, page = 2 })
                    |> Expect.equal ("/media?q=dune&library=" ++ Library.idToString movies ++ "&probeFailed=true&page=2")
        , test "blank search text and filters are no filter" <|
            \_ ->
                List.map parse [ "/media?q=%20%20&library=", "/media?probeFailed=maybe&page=-1" ]
                    |> Expect.equal [ Just Route.mediaFiles, Just Route.mediaFiles ]
        , test "search text is trimmed" <|
            \_ ->
                parse "/media?q=%20dune%20"
                    |> Expect.equal (Just (MediaFiles { filter = { text = "dune", libraryId = Nothing, probeFailed = Nothing }, page = 1 }))
        , test "a file's page and the media files are one section" <|
            \_ ->
                [ Route.section (MediaFile (MediaFile.idFromUrl "x"))
                , Route.section (MediaFiles { filter = { text = "dune", libraryId = Nothing, probeFailed = Nothing }, page = 4 })
                ]
                    |> Expect.equal [ Route.mediaFiles, Route.mediaFiles ]
        , test "an audit's page is under Audits" <|
            \_ ->
                Route.section (Audit { slug = "dv-profile-5", page = 2 })
                    |> Expect.equal Audits
        ]


roundTrip : Route -> Test
roundTrip route =
    test (Route.toPath route) <|
        \_ -> parse (Route.toPath route) |> Expect.equal (Just route)


movies : Library.Id
movies =
    Library.idFromUrl "01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a51"


parse : String -> Maybe Route
parse path =
    Url.fromString ("http://lux.test" ++ path)
        |> Maybe.andThen Route.fromUrl
