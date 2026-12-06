module ContractTest exposing (suite)

{-| The decoders accept what the server sends, and the encoders produce what
it accepts, checked against the fixtures the server's tests render (see
`ContractFixtures`).
-}

import Api
import Api.Library as Library
import ContractFixtures
import Dict
import Expect
import Json.Decode as Decode exposing (Decoder)
import Json.Encode as Encode
import Test exposing (Test, describe, test)
import Time


suite : Test
suite =
    describe "contract"
        [ test "health" <|
            \_ ->
                decode Api.buildDecoder ContractFixtures.health
                    |> Expect.equal (Ok { version = "2026.12.06-1", commit = "8e17fbf" })
        , test "libraries" <|
            \_ ->
                decode (Decode.list Library.decoder) ContractFixtures.libraries
                    |> Result.map
                        (List.map
                            (\library ->
                                { id = Library.idToString library.id
                                , name = library.name
                                , path = library.path
                                , isEnabled = library.isEnabled
                                , lastScannedAt = Maybe.map Time.posixToMillis library.lastScannedAt
                                , createdAt = Time.posixToMillis library.createdAt
                                , updatedAt = Time.posixToMillis library.updatedAt
                                }
                            )
                        )
                    |> Expect.equal
                        (Ok
                            [ { id = "01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a51"
                              , name = "Movies"
                              , path = "/media/movies"
                              , isEnabled = True
                              , lastScannedAt = Just 1765012345678
                              , createdAt = 1764000000000
                              , updatedAt = 1764500000000
                              }
                            , { id = "01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a52"
                              , name = "TV shows"
                              , path = "/media/tv"
                              , isEnabled = False
                              , lastScannedAt = Nothing
                              , createdAt = 1764000000000
                              , updatedAt = 1764000000000
                              }
                            ]
                        )
        , test "library fields" <|
            \_ ->
                decode Decode.value ContractFixtures.libraryFields
                    |> Result.map canonical
                    |> Expect.equal
                        (Ok (canonical (Library.encodeFields { name = "Movies", path = "/media/movies", isEnabled = True })))
        , describe "errors"
            [ test "without fields" <|
                \_ ->
                    decode Api.problemDecoder ContractFixtures.errorLibraryNotFound
                        |> Expect.equal
                            (Ok
                                { code = "library_not_found"
                                , message = "no library has this id"
                                , fields = Dict.empty
                                , requestId = Nothing
                                }
                            )
            , test "with fields" <|
                \_ ->
                    decode Api.problemDecoder ContractFixtures.errorValidationFailed
                        |> Result.map (\problem -> ( problem.code, Dict.keys problem.fields ))
                        |> Expect.equal (Ok ( "validation_failed", [ "name", "path" ] ))
            ]
        ]


decode : Decoder a -> String -> Result String a
decode decoder json =
    Decode.decodeString decoder json
        |> Result.mapError Decode.errorToString


{-| A flat JSON object as a string with its keys sorted, so two objects
compare equal whatever order their keys were written in.
-}
canonical : Encode.Value -> String
canonical value =
    case Decode.decodeValue (Decode.keyValuePairs Decode.value) value of
        Ok pairs ->
            pairs
                |> List.sortBy Tuple.first
                |> Encode.object
                |> Encode.encode 0

        Err error ->
            Decode.errorToString error
