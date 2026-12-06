module Ui.Field exposing (select, switch, text)

{-| Form inputs, each with its label, help and the server's error for it.
-}

import Html exposing (Html, button, div, label, option, p, span)
import Html.Attributes exposing (attribute, class, classList, disabled, for, id, placeholder, selected, type_, value)
import Html.Events exposing (onClick, onInput)


{-| A one-line text input. `error` is the server's message for this field; it
replaces `help` while there is one.
-}
text :
    { id : String
    , label : String
    , value : String
    , placeholder : String
    , help : Maybe String
    , error : Maybe String
    , onInput : String -> msg
    }
    -> Html msg
text config =
    let
        describedBy =
            config.id ++ "-description"

        description =
            case ( config.error, config.help ) of
                ( Just error, _ ) ->
                    p [ id describedBy, class "mt-2 text-sm text-red-600" ] [ Html.text error ]

                ( Nothing, Just help ) ->
                    p [ id describedBy, class "mt-2 text-sm text-gray-500" ] [ Html.text help ]

                ( Nothing, Nothing ) ->
                    Html.text ""
    in
    div []
        [ label [ for config.id, class "block text-sm/6 font-medium text-gray-900" ] [ Html.text config.label ]
        , div [ class "mt-2" ]
            [ Html.input
                [ id config.id
                , type_ "text"
                , value config.value
                , placeholder config.placeholder
                , onInput config.onInput
                , attribute "autocomplete" "off"
                , attribute "spellcheck" "false"
                , attribute "aria-describedby" describedBy
                , attribute "aria-invalid"
                    (if config.error == Nothing then
                        "false"

                     else
                        "true"
                    )
                , class "block w-full rounded-md bg-white px-3 py-1.5 text-base text-gray-900 outline-1 -outline-offset-1 placeholder:text-gray-400 focus:outline-2 focus:-outline-offset-2 sm:text-sm/6"
                , classList
                    [ ( "outline-gray-300 focus:outline-indigo-600", config.error == Nothing )
                    , ( "outline-red-300 focus:outline-red-600", config.error /= Nothing )
                    ]
                ]
                []
            ]
        , description
        ]


{-| An on/off switch.
-}
switch :
    { id : String
    , label : String
    , description : String
    , checked : Bool
    , onToggle : msg
    }
    -> Html msg
switch config =
    div [ class "flex items-center justify-between gap-x-6" ]
        [ span [ class "flex grow flex-col" ]
            [ label [ for config.id, class "text-sm/6 font-medium text-gray-900" ] [ Html.text config.label ]
            , span [ class "text-sm text-gray-500" ] [ Html.text config.description ]
            ]
        , button
            [ id config.id
            , type_ "button"
            , attribute "role" "switch"
            , attribute "aria-checked"
                (if config.checked then
                    "true"

                 else
                    "false"
                )
            , onClick config.onToggle
            , class "relative inline-flex h-6 w-11 shrink-0 cursor-pointer rounded-full p-0.5 transition-colors duration-200 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-indigo-600"
            , classList
                [ ( "bg-indigo-600", config.checked )
                , ( "bg-gray-200", not config.checked )
                ]
            ]
            [ span
                [ attribute "aria-hidden" "true"
                , class "size-5 rounded-full bg-white shadow-xs ring-1 ring-gray-900/5 transition-transform duration-200"
                , classList [ ( "translate-x-5", config.checked ) ]
                ]
                []
            ]
        ]


{-| A choice from a list. `options` are `( value, label )` pairs; `error`
replaces `help` while there is one, as with `text`.
-}
select :
    { id : String
    , label : String
    , value : String
    , options : List ( String, String )
    , help : Maybe String
    , error : Maybe String
    , disabled : Bool
    , onChange : String -> msg
    }
    -> Html msg
select config =
    let
        describedBy =
            config.id ++ "-description"
    in
    div []
        [ label [ for config.id, class "block text-sm/6 font-medium text-gray-900" ] [ Html.text config.label ]
        , div [ class "mt-2" ]
            [ Html.select
                [ id config.id
                , value config.value
                , disabled config.disabled
                , onInput config.onChange
                , attribute "aria-describedby" describedBy
                , attribute "aria-invalid"
                    (if config.error == Nothing then
                        "false"

                     else
                        "true"
                    )
                , class "block w-full rounded-md bg-white py-1.5 pr-8 pl-3 disabled:opacity-50 text-base text-gray-900 outline-1 -outline-offset-1 focus:outline-2 focus:-outline-offset-2 sm:text-sm/6"
                , classList
                    [ ( "outline-gray-300 focus:outline-indigo-600", config.error == Nothing )
                    , ( "outline-red-300 focus:outline-red-600", config.error /= Nothing )
                    ]
                ]
                (List.map
                    (\( optionValue, optionLabel ) ->
                        option [ value optionValue, selected (optionValue == config.value) ] [ Html.text optionLabel ]
                    )
                    config.options
                )
            ]
        , case ( config.error, config.help ) of
            ( Just error, _ ) ->
                p [ id describedBy, class "mt-2 text-sm text-red-600" ] [ Html.text error ]

            ( Nothing, Just help ) ->
                p [ id describedBy, class "mt-2 text-sm text-gray-500" ] [ Html.text help ]

            ( Nothing, Nothing ) ->
                Html.text ""
        ]
