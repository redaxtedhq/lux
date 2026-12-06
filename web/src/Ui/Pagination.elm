module Ui.Pagination exposing (view)

{-| "Showing 51–100 of 123", with links to the pages either side. The page
number is in the URL, so the browser's Back returns to the previous page.
-}

import Api
import Api.Preferences exposing (Preferences)
import Format
import Html exposing (Html, a, div, nav, p, text)
import Html.Attributes exposing (attribute, class)
import Route exposing (Route)
import Ui.Icon as Icon


{-| `toRoute` gives a page number's address; `total` says how many there are
in all ("123 files"), for a page past the end.
-}
view : Preferences -> { toRoute : Int -> Route, total : Int -> String } -> Api.Page a -> Html msg
view preferences config page =
    let
        first =
            (page.page - 1) * page.pageSize + 1

        last =
            min page.total (page.page * page.pageSize)

        hasNext =
            page.page * page.pageSize < page.total

        link toPage =
            a
                [ Route.href (config.toRoute toPage)
                , class "inline-flex items-center gap-x-1 rounded-md bg-white px-3 py-2 text-sm font-semibold text-gray-900 shadow-xs ring-1 ring-gray-300 ring-inset hover:bg-gray-50"
                ]
    in
    nav [ attribute "aria-label" "Pages", class "mt-4 flex items-center justify-between" ]
        [ p [ class "text-sm text-gray-700" ]
            [ text
                (if first > last then
                    config.total page.total ++ " in all"

                 else
                    "Showing " ++ Format.count preferences first ++ "–" ++ Format.count preferences last ++ " of " ++ Format.count preferences page.total
                )
            ]
        , div [ class "flex gap-x-3" ]
            [ if page.page > 1 then
                link (min (page.page - 1) (lastPage page)) [ Icon.view "size-4" Icon.back, text "Previous" ]

              else
                text ""
            , if hasNext then
                link (page.page + 1) [ text "Next", Icon.view "size-4" Icon.forward ]

              else
                text ""
            ]
        ]


{-| The last page with results on it.
-}
lastPage : Api.Page a -> Int
lastPage page =
    max 1 ((page.total + page.pageSize - 1) // page.pageSize)
