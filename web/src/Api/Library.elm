module Api.Library exposing
    ( Library, Id, idToString, idFromUrl, idDecoder, decoder
    , Fields, encodeFields
    , list, create, update, delete
    )

{-| Libraries: the directories the user wants scanned.

@docs Library, Id, idToString, idFromUrl, idDecoder, decoder
@docs Fields, encodeFields
@docs list, create, update, delete

-}

import Api
import Iso8601
import Json.Decode as Decode exposing (Decoder)
import Json.Encode as Encode
import Time


type alias Library =
    { id : Id
    , name : String
    , path : String
    , isEnabled : Bool
    , lastScannedAt : Maybe Time.Posix
    , createdAt : Time.Posix
    , updatedAt : Time.Posix
    }


{-| From the server, so a library's id can't be mixed up with another kind,
or from a URL the server gave a link to (see `idFromUrl`).
-}
type Id
    = Id String


idToString : Id -> String
idToString (Id id) =
    id


{-| An id from the address bar. It may have been typed or mangled, but the
server checks every id it's sent, and answers about one it doesn't know.
-}
idFromUrl : String -> Id
idFromUrl =
    Id


idDecoder : Decoder Id
idDecoder =
    Decode.map Id Decode.string


decoder : Decoder Library
decoder =
    Decode.map7 Library
        (Decode.field "id" idDecoder)
        (Decode.field "name" Decode.string)
        (Decode.field "path" Decode.string)
        (Decode.field "isEnabled" Decode.bool)
        (Decode.field "lastScannedAt" (Decode.nullable Iso8601.decoder))
        (Decode.field "createdAt" Iso8601.decoder)
        (Decode.field "updatedAt" Iso8601.decoder)


{-| What the user chooses when adding or editing a library. The server
validates and normalizes it.
-}
type alias Fields =
    { name : String
    , path : String
    , isEnabled : Bool
    }


encodeFields : Fields -> Encode.Value
encodeFields fields =
    Encode.object
        [ ( "name", Encode.string fields.name )
        , ( "path", Encode.string fields.path )
        , ( "isEnabled", Encode.bool fields.isEnabled )
        ]


{-| Every library, ordered by name.
-}
list : (Result Api.Error (List Library) -> msg) -> Cmd msg
list toMsg =
    Api.get "/libraries" (Api.expectJson toMsg (Decode.list decoder))


create : Fields -> (Result Api.Error Library -> msg) -> Cmd msg
create fields toMsg =
    Api.post "/libraries" (encodeFields fields) (Api.expectJson toMsg decoder)


update : Id -> Fields -> (Result Api.Error Library -> msg) -> Cmd msg
update id fields toMsg =
    Api.put (path id) (encodeFields fields) (Api.expectJson toMsg decoder)


{-| Forgets the library and the files found in it. Files on disk are never
touched.
-}
delete : Id -> (Result Api.Error () -> msg) -> Cmd msg
delete id toMsg =
    Api.delete (path id) (Api.expectNothing toMsg)


path : Id -> String
path id =
    "/libraries/" ++ idToString id
