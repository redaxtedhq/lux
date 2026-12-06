module Api exposing (Build, getBuild)

{-| Requests to the Lūx server's JSON API.
-}

import Http
import Json.Decode as Decode exposing (Decoder)


{-| Which build of the server is running.
-}
type alias Build =
    { version : String
    , commit : String
    }


getBuild : (Result Http.Error Build -> msg) -> Cmd msg
getBuild toMsg =
    Http.get
        { url = "/api/health"
        , expect = Http.expectJson toMsg buildDecoder
        }


buildDecoder : Decoder Build
buildDecoder =
    Decode.map2 Build
        (Decode.field "version" Decode.string)
        (Decode.field "commit" Decode.string)
