module Api.Severity exposing (Severity(..), decoder)

{-| How much an audit's findings matter.

@docs Severity, decoder

-}

import Json.Decode as Decode exposing (Decoder)


type Severity
    = Info
    | Warning
    | Error


decoder : Decoder Severity
decoder =
    Decode.string
        |> Decode.andThen
            (\text ->
                case text of
                    "info" ->
                        Decode.succeed Info

                    "warning" ->
                        Decode.succeed Warning

                    "error" ->
                        Decode.succeed Error

                    _ ->
                        Decode.fail ("unknown severity " ++ text)
            )
