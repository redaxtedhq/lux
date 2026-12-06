module ApiTest exposing (suite)

import Api
import ContractFixtures
import Dict
import Expect
import Http
import Json.Decode as Decode
import Test exposing (Test, describe, test)


suite : Test
suite =
    describe "Api.resolve"
        [ test "a success body is decoded" <|
            \_ ->
                Api.resolve Api.buildDecoder (Http.GoodStatus_ (metadata 200) ContractFixtures.health)
                    |> Result.map .version
                    |> Expect.equal (Ok "2026.12.06-1")
        , test "an empty success body is null" <|
            \_ ->
                Api.resolve (Decode.null ()) (Http.GoodStatus_ (metadata 204) "")
                    |> Expect.equal (Ok ())
        , test "an error body is a problem, with the request id" <|
            \_ ->
                case
                    Api.resolve Decode.value
                        (Http.BadStatus_ (withRequestId "a1b2c3" (metadata 422)) ContractFixtures.errorValidationFailed)
                of
                    Err (Api.Rejected problem) ->
                        Expect.equal
                            ( problem.code, Dict.member "name" problem.fields, problem.requestId )
                            ( "validation_failed", True, Just "a1b2c3" )

                    _ ->
                        Expect.fail "expected a problem"
        , test "an error that isn't the server's body is unexpected" <|
            \_ ->
                Api.resolve Decode.value (Http.BadStatus_ (metadata 502) "<html>Bad Gateway</html>")
                    |> Expect.equal (Err (Api.Unexpected "502 status"))
        , test "no answer is unreachable" <|
            \_ ->
                Api.resolve Decode.value Http.NetworkError_
                    |> Expect.equal (Err Api.Unreachable)
        , test "internal errors are described with their request id" <|
            \_ ->
                Api.describeError
                    (Api.Rejected { code = "internal", message = "it broke", fields = Dict.empty, requestId = Just "a1b2c3" })
                    |> Expect.equal "it broke (request a1b2c3)"
        ]


metadata : Int -> Http.Metadata
metadata status =
    { url = "/api/test", statusCode = status, statusText = "status", headers = Dict.empty }


withRequestId : String -> Http.Metadata -> Http.Metadata
withRequestId id meta =
    { meta | headers = Dict.insert "x-request-id" id meta.headers }
