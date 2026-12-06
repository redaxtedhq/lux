module Ui.Dialog exposing (view)

{-| A modal dialog: the page behind it is inert, focus starts inside it and
stays there, and Escape closes it.

Open one by rendering it, close one by not rendering it any more. The browser
does the modal part: `<lux-modal>` (in `main.js`) calls `showModal()` on the
`<dialog>` inside it, which Elm can't. When the browser closes the dialog
itself (Escape), `onClose` tells the page to stop rendering it.

There's deliberately no closing on a backdrop click: dragging a text selection
out of an input ends with one, and would throw away what was typed.

-}

import Html exposing (Html, div, node)
import Html.Attributes exposing (attribute, class)
import Html.Events exposing (on)
import Json.Decode as Decode


view :
    { onClose : msg
    , labelledBy : String
    }
    -> List (Html msg)
    -> Html msg
view config content =
    node "lux-modal"
        []
        [ node "dialog"
            [ attribute "aria-labelledby" config.labelledBy
            , on "close" (Decode.succeed config.onClose)
            , class "m-auto w-full max-w-lg overflow-visible rounded-lg bg-transparent p-0 backdrop:bg-gray-500/75"
            ]
            [ div [ class "rounded-lg bg-white px-4 pt-5 pb-4 text-left shadow-xl sm:p-6" ] content ]
        ]
