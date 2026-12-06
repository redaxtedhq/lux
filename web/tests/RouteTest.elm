module RouteTest exposing (suite)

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
                , Audits
                , Audit { slug = "dv-profile-5", page = 1 }
                , Audit { slug = "dv-profile-5", page = 3 }
                , History
                , Settings
                ]
            )
        , test "unknown paths match no route" <|
            \_ -> parse "/nope" |> Expect.equal Nothing
        , test "query strings don't affect the route" <|
            \_ -> parse "/history?page=2" |> Expect.equal (Just History)
        , test "an audit's first page has no page number" <|
            \_ ->
                Route.toPath (Audit { slug = "dv-profile-5", page = 1 })
                    |> Expect.equal "/audits/dv-profile-5"
        , test "a missing or nonsensical page number is the first page" <|
            \_ ->
                List.map parse [ "/audits/dv-profile-5", "/audits/dv-profile-5?page=0", "/audits/dv-profile-5?page=x" ]
                    |> Expect.equal (List.repeat 3 (Just (Audit { slug = "dv-profile-5", page = 1 })))
        , test "an audit's page is under Audits" <|
            \_ ->
                Route.section (Audit { slug = "dv-profile-5", page = 2 })
                    |> Expect.equal Audits
        ]


roundTrip : Route -> Test
roundTrip route =
    test (Route.toPath route) <|
        \_ -> parse (Route.toPath route) |> Expect.equal (Just route)


parse : String -> Maybe Route
parse path =
    Url.fromString ("http://lux.test" ++ path)
        |> Maybe.andThen Route.fromUrl
