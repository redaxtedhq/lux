module Api exposing
    ( Error(..), Problem, describeError
    , get, post, put, delete
    , expectJson, expectNothing, expectText, resolve, problemDecoder
    , with, Labeled, labeled
    , Page, pageDecoder
    , Build, getBuild, buildDecoder
    )

{-| Requests to the Lūx server's JSON API, and what can go wrong with them.

Every endpoint lives under `/api` and answers errors with the same body, which
becomes a `Problem`. Modules under `Api.*` hold each group's types, decoders
and requests.


# Errors

@docs Error, Problem, describeError


# Requests

@docs get, post, put, delete


# Responses

@docs expectJson, expectNothing, expectText, resolve, problemDecoder


# Decoding

@docs with, Labeled, labeled


# Pages

@docs Page, pageDecoder


# Health

@docs Build, getBuild, buildDecoder

-}

import Dict exposing (Dict)
import Http
import Json.Decode as Decode exposing (Decoder)
import Json.Encode as Encode



-- ERRORS


{-| Why a request failed.

  - `Rejected`: the server answered with its error body.
  - `Unreachable`: no answer at all.
  - `Unexpected`: an answer we couldn't read, which is a bug on one side or
    the other.

-}
type Error
    = Rejected Problem
    | Unreachable
    | Unexpected String


{-| The server's error body. Branch on `code`; show `message`, a lowercase
clause meant to follow "Couldn't …: ". `fields` maps invalid fields to
sentences to show next to their inputs, and is empty unless `code` is
`"validation_failed"`. `requestId` finds the server's log lines for the request.
-}
type alias Problem =
    { code : String
    , message : String
    , fields : Dict String String
    , requestId : Maybe String
    }


{-| A lowercase clause, to follow "Couldn't load the libraries: ".
-}
describeError : Error -> String
describeError error =
    case error of
        Rejected problem ->
            case ( problem.code, problem.requestId ) of
                ( "internal", Just requestId ) ->
                    problem.message ++ " (request " ++ requestId ++ ")"

                _ ->
                    problem.message

        Unreachable ->
            "the server isn't answering"

        Unexpected detail ->
            "the server's answer couldn't be read (" ++ detail ++ ")"



-- REQUESTS


{-| `path` is below `/api`, e.g. `"/libraries"`.
-}
get : String -> Http.Expect msg -> Cmd msg
get path expect =
    request "GET" path Http.emptyBody expect


post : String -> Encode.Value -> Http.Expect msg -> Cmd msg
post path body expect =
    request "POST" path (Http.jsonBody body) expect


put : String -> Encode.Value -> Http.Expect msg -> Cmd msg
put path body expect =
    request "PUT" path (Http.jsonBody body) expect


delete : String -> Http.Expect msg -> Cmd msg
delete path expect =
    request "DELETE" path Http.emptyBody expect


request : String -> String -> Http.Body -> Http.Expect msg -> Cmd msg
request method path body expect =
    Http.request
        { method = method
        , headers = []
        , url = "/api" ++ path
        , body = body
        , expect = expect
        , timeout = Nothing
        , tracker = Nothing
        }



-- RESPONSES


expectJson : (Result Error a -> msg) -> Decoder a -> Http.Expect msg
expectJson toMsg decoder =
    Http.expectStringResponse toMsg (resolve decoder)


{-| For responses without a body, such as a 204.
-}
expectNothing : (Result Error () -> msg) -> Http.Expect msg
expectNothing toMsg =
    Http.expectStringResponse toMsg (resolve (Decode.succeed ()))


{-| A success body as it is, without reading it as JSON; error bodies are
still `Problem`s.
-}
expectText : (Result Error String -> msg) -> Http.Expect msg
expectText toMsg =
    Http.expectStringResponse toMsg
        (\response ->
            case response of
                Http.GoodStatus_ _ body ->
                    Ok body

                _ ->
                    resolve Decode.string response
        )


{-| Reads a response: a success body with `decoder`, an error body as a
`Problem`. An empty success body decodes as `null`.
-}
resolve : Decoder a -> Http.Response String -> Result Error a
resolve decoder response =
    case response of
        Http.GoodStatus_ _ body ->
            Decode.decodeString decoder (orNull body)
                |> Result.mapError (Decode.errorToString >> Unexpected)

        Http.BadStatus_ metadata body ->
            case Decode.decodeString problemDecoder body of
                Ok problem ->
                    Err (Rejected { problem | requestId = Dict.get "x-request-id" metadata.headers })

                Err _ ->
                    Err (Unexpected (String.fromInt metadata.statusCode ++ " " ++ metadata.statusText))

        Http.NetworkError_ ->
            Err Unreachable

        Http.Timeout_ ->
            Err Unreachable

        Http.BadUrl_ url ->
            Err (Unexpected ("bad URL " ++ url))


orNull : String -> String
orNull body =
    if String.isEmpty body then
        "null"

    else
        body


{-| The error body alone; `requestId` comes from a header, so it's `Nothing`.
-}
problemDecoder : Decoder Problem
problemDecoder =
    Decode.map4 Problem
        (Decode.field "code" Decode.string)
        (Decode.field "message" Decode.string)
        (Decode.field "fields" (Decode.nullable (Decode.dict Decode.string))
            |> Decode.map (Maybe.withDefault Dict.empty)
        )
        (Decode.succeed Nothing)



-- DECODING


{-| One more field, for records with more than `Decode.map8` takes:

    Decode.succeed Summary
        |> Api.with "id" idDecoder
        |> Api.with "name" Decode.string

-}
with : String -> Decoder a -> Decoder (a -> b) -> Decoder b
with name decoder =
    Decode.map2 (|>) (Decode.field name decoder)


{-| A value the server derived, with what to show for it: `value` is for
comparing and grouping (`"dts_hd_ma"`), `label` for reading ("DTS-HD MA").
-}
type alias Labeled =
    { value : String
    , label : String
    }


{-| The value at `name` and its label at `labelName` (usually `name` and
`name ++ "Label"`).
-}
labeled : String -> String -> Decoder Labeled
labeled name labelName =
    Decode.map2 Labeled
        (Decode.field name Decode.string)
        (Decode.field labelName Decode.string)



-- PAGES


{-| One page of a list that grows with the media. `page` counts from 1; a
page past the end has no results, and `total` counts the whole list.
-}
type alias Page a =
    { results : List a
    , total : Int
    , page : Int
    , pageSize : Int
    }


pageDecoder : Decoder a -> Decoder (Page a)
pageDecoder resultDecoder =
    Decode.map4 Page
        (Decode.field "results" (Decode.list resultDecoder))
        (Decode.field "total" Decode.int)
        (Decode.field "page" Decode.int)
        (Decode.field "pageSize" Decode.int)



-- HEALTH


{-| Which build of the server is running.
-}
type alias Build =
    { version : String
    , commit : String
    }


getBuild : (Result Error Build -> msg) -> Cmd msg
getBuild toMsg =
    get "/health" (expectJson toMsg buildDecoder)


buildDecoder : Decoder Build
buildDecoder =
    Decode.map2 Build
        (Decode.field "version" Decode.string)
        (Decode.field "commit" Decode.string)
