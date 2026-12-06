module Ui.Shell exposing (Config, view)

{-| The frame around every page: a fixed sidebar with navigation and the
running build, and the page content beside it.
-}

import Api
import Html exposing (Html, a, button, div, img, kbd, li, main_, nav, p, span, text, ul)
import Html.Attributes exposing (alt, attribute, class, classList, src, type_)
import Html.Events exposing (onClick)
import Route exposing (Route)
import Ui.Icon as Icon exposing (Icon)


type alias Config msg =
    { route : Maybe Route
    , build : Maybe Api.Build

    -- The server can't be reached, so what's shown isn't kept up to date.
    , isDisconnected : Bool

    -- Opens the search palette, and the keys that do the same ("⌘K").
    , onSearch : msg
    , searchShortcut : String
    }


view : Config msg -> List (Html msg) -> Html msg
view config content =
    div []
        [ sidebar config
        , main_ [ class "py-10 pl-72" ]
            [ div [ class "px-8" ]
                (if config.isDisconnected then
                    disconnected :: content

                 else
                    content
                )
            ]
        ]


disconnected : Html msg
disconnected =
    p [ attribute "role" "status", class "mb-8 rounded-md bg-yellow-50 p-4 text-sm text-yellow-800" ]
        [ text "Can't reach the Lūx server, so this page isn't being kept up to date. It catches up once the server is back." ]


sidebar : Config msg -> Html msg
sidebar config =
    div [ class "fixed inset-y-0 z-50 flex w-72 flex-col" ]
        [ div [ class "flex grow flex-col gap-y-5 overflow-y-auto border-r border-gray-200 bg-white px-6" ]
            [ div [ class "flex h-16 shrink-0 items-center" ]
                [ img [ src "/logo.svg", alt "Lūx", class "h-8 w-auto" ] [] ]
            , searchButton config
            , nav [ class "flex flex-1 flex-col" ]
                [ ul [ attribute "role" "list", class "-mx-2 flex-1 space-y-1" ]
                    (List.map (navItem config.route) navigation)
                ]
            , buildInfo config.build
            ]
        ]


{-| Looks like a search field, and opens the search palette.
-}
searchButton : Config msg -> Html msg
searchButton config =
    button
        [ type_ "button"
        , onClick config.onSearch
        , attribute "aria-keyshortcuts"
            (if String.startsWith "⌘" config.searchShortcut then
                "Meta+K"

             else
                "Control+K"
            )
        , class "-mx-2 flex cursor-pointer items-center gap-x-3 rounded-md px-2 py-1.5 text-sm/6 text-gray-500 ring-1 ring-gray-200 hover:ring-gray-300"
        ]
        [ Icon.view "size-5 shrink-0 text-gray-400" Icon.search
        , span [ class "flex-1 text-left" ] [ text "Search" ]
        , kbd [ class "font-sans text-xs text-gray-400" ] [ text config.searchShortcut ]
        ]


navigation : List ( Route, String, Icon )
navigation =
    [ ( Route.Dashboard, "Dashboard", Icon.dashboard )
    , ( Route.Libraries, "Libraries", Icon.libraries )
    , ( Route.mediaFiles, "Media files", Icon.mediaFiles )
    , ( Route.Audits, "Audits", Icon.audits )
    , ( Route.History, "History", Icon.history )
    , ( Route.Settings, "Settings", Icon.settings )
    ]


navItem : Maybe Route -> ( Route, String, Icon ) -> Html msg
navItem current ( route, label, icon ) =
    let
        isCurrent =
            Maybe.map Route.section current == Just route
    in
    li []
        [ a
            [ Route.href route
            , class "group flex gap-x-3 rounded-md p-2 text-sm/6 font-semibold text-gray-700"
            , classList
                [ ( "bg-gray-50 text-indigo-600", isCurrent )
                , ( "hover:bg-gray-50 hover:text-indigo-600", not isCurrent )
                ]
            , attribute "aria-current"
                (if isCurrent then
                    "page"

                 else
                    "false"
                )
            ]
            [ Icon.view
                (if isCurrent then
                    "size-6 shrink-0 text-indigo-600"

                 else
                    "size-6 shrink-0 text-gray-400 group-hover:text-indigo-600"
                )
                icon
            , text label
            ]
        ]


buildInfo : Maybe Api.Build -> Html msg
buildInfo build =
    case build of
        Just { version, commit } ->
            div [ class "mb-6 flex flex-col items-center text-xs/5 font-light text-gray-500" ]
                [ span [] [ text version ]
                , span [ class "font-mono" ] [ text commit ]
                ]

        Nothing ->
            text ""
