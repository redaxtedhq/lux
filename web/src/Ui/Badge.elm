module Ui.Badge exposing (Color(..), view)

{-| A short label on a colored background: a library's state, an audit's
severity.
-}

import Html exposing (Html, span, text)
import Html.Attributes exposing (class)


type Color
    = Gray
    | Green
    | Indigo
    | Yellow
    | Red


view : Color -> String -> Html msg
view color label =
    span
        [ class "inline-flex items-center rounded-md px-1.5 py-0.5 text-xs font-medium ring-1 ring-inset"
        , class (colors color)
        ]
        [ text label ]


colors : Color -> String
colors color =
    case color of
        Gray ->
            "bg-gray-50 text-gray-600 ring-gray-500/10"

        Green ->
            "bg-green-50 text-green-700 ring-green-600/20"

        Indigo ->
            "bg-indigo-50 text-indigo-700 ring-indigo-600/20"

        Yellow ->
            "bg-yellow-50 text-yellow-800 ring-yellow-600/20"

        Red ->
            "bg-red-50 text-red-700 ring-red-600/10"
