module Remote exposing (Remote(..), fromResult, map)

{-| Data a page fetches from the server, as it arrives.
-}

import Api


type Remote a
    = Loading
    | Failed Api.Error
    | Loaded a


fromResult : Result Api.Error a -> Remote a
fromResult result =
    case result of
        Ok value ->
            Loaded value

        Err error ->
            Failed error


map : (a -> b) -> Remote a -> Remote b
map f remote =
    case remote of
        Loaded value ->
            Loaded (f value)

        Loading ->
            Loading

        Failed error ->
            Failed error
