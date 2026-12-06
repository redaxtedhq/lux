module Api.MediaFile exposing (Id, idToString, idDecoder)

{-| Media files: what a scan found under a library. Only their ids so far;
the files themselves come with their own page.

@docs Id, idToString, idDecoder

-}

import Json.Decode as Decode exposing (Decoder)


{-| Only ever from the server.
-}
type Id
    = Id String


idToString : Id -> String
idToString (Id id) =
    id


idDecoder : Decoder Id
idDecoder =
    Decode.map Id Decode.string
