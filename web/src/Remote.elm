module Remote exposing (Remote(..), fromResult)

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
