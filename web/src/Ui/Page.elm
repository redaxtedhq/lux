module Ui.Page exposing (empty, errorBanner, header)

{-| Pieces every page uses.
-}

import Html exposing (Html, div, h1, p, text)
import Html.Attributes exposing (attribute, class)


{-| The page's title, an optional line about it, and its main actions on the
right.
-}
header : { title : String, description : Maybe String, actions : List (Html msg) } -> Html msg
header config =
    div [ class "flex items-end justify-between gap-x-6" ]
        [ div [ class "min-w-0" ]
            [ h1 [ class "text-3xl font-bold tracking-tight text-gray-900" ] [ text config.title ]
            , case config.description of
                Just description ->
                    p [ class "mt-2 text-sm text-gray-500" ] [ text description ]

                Nothing ->
                    text ""
            ]
        , div [ class "flex shrink-0 gap-x-3" ] config.actions
        ]


{-| Something that went wrong, with whatever lets the user try again.
-}
errorBanner : String -> List (Html msg) -> Html msg
errorBanner message actions =
    div [ attribute "role" "alert", class "flex items-center justify-between gap-x-6 rounded-md bg-red-50 p-4" ]
        [ p [ class "text-sm text-red-800" ] [ text message ]
        , div [ class "flex shrink-0 gap-x-3" ] actions
        ]


{-| What's shown where a list has nothing in it.
-}
empty : String -> Html msg
empty message =
    p [ class "rounded-lg border-2 border-dashed border-gray-300 p-12 text-center text-sm text-gray-500" ]
        [ text message ]
