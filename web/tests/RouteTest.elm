module RouteTest exposing (suite)

import Expect
import Route exposing (Route(..))
import Test exposing (Test, describe, test)
import Url


suite : Test
suite =
    describe "Route"
        [ describe "round trip"
            (List.map roundTrip [ Dashboard, Libraries, Audits, History, Settings ])
        , test "unknown paths match no route" <|
            \_ -> parse "/nope" |> Expect.equal Nothing
        , test "query strings don't affect the route" <|
            \_ -> parse "/history?page=2" |> Expect.equal (Just History)
        ]


roundTrip : Route -> Test
roundTrip route =
    test (Route.toPath route) <|
        \_ -> parse (Route.toPath route) |> Expect.equal (Just route)


parse : String -> Maybe Route
parse path =
    Url.fromString ("http://lux.test" ++ path)
        |> Maybe.andThen Route.fromUrl
