module Ui.Button exposing (Style(..), view)

{-| Buttons. Behavior (`onClick`, `type_ "submit"`, `disabled`) comes in as
attributes; a disabled button is dimmed.
-}

import Html exposing (Html, button, text)
import Html.Attributes exposing (class, type_)


type Style
    = Primary
    | Secondary
    | Danger
      -- Text only, for actions in a row of content.
    | Quiet
    | QuietDanger


view : Style -> List (Html.Attribute msg) -> String -> Html msg
view style attributes label =
    button
        (type_ "button" :: class shared :: class (look style) :: attributes)
        [ text label ]


shared : String
shared =
    "cursor-pointer text-sm font-semibold disabled:cursor-default disabled:opacity-50 focus-visible:outline-2 focus-visible:outline-offset-2"


look : Style -> String
look style =
    case style of
        Primary ->
            solid ++ " bg-indigo-600 text-white hover:enabled:bg-indigo-500 focus-visible:outline-indigo-600"

        Secondary ->
            solid ++ " bg-white text-gray-900 ring-1 ring-gray-300 ring-inset hover:enabled:bg-gray-50 focus-visible:outline-indigo-600"

        Danger ->
            solid ++ " bg-red-600 text-white hover:enabled:bg-red-500 focus-visible:outline-red-600"

        Quiet ->
            "rounded-sm text-indigo-600 hover:enabled:text-indigo-500 focus-visible:outline-indigo-600"

        QuietDanger ->
            "rounded-sm text-red-600 hover:enabled:text-red-500 focus-visible:outline-red-600"


solid : String
solid =
    "inline-flex items-center gap-x-1.5 rounded-md px-3 py-2 shadow-xs"
