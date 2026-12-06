port module SearchPalette exposing
    ( Model(..), Search, closed, open, close
    , Msg(..), update, subscriptions
    , view
    , Key(..)
    )

{-| A search over the media files from anywhere: ⌘K or Ctrl K (or `/`)
opens it, typing searches, the arrow keys choose a file and Enter opens its
page. It's `GET /api/media-files?q=`, the same search as the media files page,
whose full results it links to.

`main.ts` listens for the shortcuts, since only it can keep the browser from
taking them (Ctrl K focuses the address bar in some browsers). `Main` hosts
the palette, goes where it asks, and closes it whenever the URL changes, which
covers a click on one of its links.

@docs Model, Search, closed, open, close
@docs Msg, update, subscriptions
@docs view
@docs Key

-}

import Api
import Api.Event as Event
import Api.MediaFile as MediaFile exposing (Summary)
import Api.Preferences exposing (Preferences)
import EventStream
import Format
import Html exposing (Html, a, div, input, kbd, label, li, node, p, span, text, ul)
import Html.Attributes exposing (attribute, autofocus, class, classList, for, id, placeholder, type_, value)
import Html.Events exposing (on, onInput, onMouseEnter, preventDefaultOn)
import Json.Decode as Decode
import Process
import Route exposing (Navigation(..))
import Task
import Ui.Icon as Icon
import Ui.MediaFile



-- MODEL


{-| `Closed` keeps the last number it gave a keystroke or a search, so that
an answer or a pause from an earlier opening can't pass for one of the next.
-}
type Model
    = Closed Int
    | Open Search


type alias Search =
    { text : String

    -- Counts keystrokes, so that only a pause after the last one searches.
    , keystrokes : Int

    -- Counts the searches. Only the latest one's answer is taken.
    , request : Int

    -- The latest answer, and the text it's for. It stays while the next
    -- search runs.
    , results : Maybe ( String, Result Api.Error (Api.Page Summary) )
    , isSearching : Bool

    -- Which result Enter opens, counting from 0.
    , highlighted : Int
    }


closed : Model
closed =
    Closed 0


{-| Opens the palette, empty. One that's open already stays as it is.
-}
open : Model -> Model
open model =
    case model of
        Closed last ->
            Open { text = "", keystrokes = last, request = last, results = Nothing, isSearching = False, highlighted = 0 }

        Open _ ->
            model


close : Model -> Model
close model =
    case model of
        Closed _ ->
            model

        Open search ->
            Closed (max search.keystrokes search.request)


{-| How many results the palette shows; the media files page has the rest.
-}
pageSize : Int
pageSize =
    8


{-| The keyboard shortcut, from `main.ts`.
-}
port searchShortcutPressed : (() -> msg) -> Sub msg


{-| The shortcut, and while it's open, the event stream: a scan may find or
remove files the palette shows.
-}
subscriptions : Model -> (Msg -> msg) -> Sub msg
subscriptions model toMsg =
    case model of
        Closed _ ->
            searchShortcutPressed (\_ -> toMsg ShortcutPressed)

        Open _ ->
            Sub.batch
                [ searchShortcutPressed (\_ -> toMsg ShortcutPressed)
                , EventStream.listen (StreamUpdated >> toMsg)
                ]



-- UPDATE


type Msg
    = ShortcutPressed
    | Dismissed
    | TextChanged String
    | TypingPaused Int
      -- With the search's number and text.
    | GotResults Int String (Result Api.Error (Api.Page Summary))
    | Highlighted Int
    | KeyPressed Key
    | StreamUpdated EventStream.Message


type Key
    = Up
    | Down
    | Enter


{-| With where to go, if anywhere.
-}
update : Msg -> Model -> ( Model, Cmd Msg, Maybe Navigation )
update msg model =
    case ( msg, model ) of
        ( ShortcutPressed, _ ) ->
            ( open model, Cmd.none, Nothing )

        ( Dismissed, _ ) ->
            ( close model, Cmd.none, Nothing )

        ( TextChanged text, Open search ) ->
            let
                keystrokes =
                    search.keystrokes + 1
            in
            ( Open { search | text = text, keystrokes = keystrokes }
            , Process.sleep 200 |> Task.perform (\_ -> TypingPaused keystrokes)
            , Nothing
            )

        ( TypingPaused keystrokes, Open search ) ->
            if keystrokes /= search.keystrokes || hasAnswer search then
                ( model, Cmd.none, Nothing )

            else
                searchFor search

        ( StreamUpdated message, Open search ) ->
            let
                changesFiles =
                    case message of
                        EventStream.Received Event.LibraryScanFinished ->
                            True

                        EventStream.Received (Event.ScanFinished _) ->
                            True

                        EventStream.Received Event.Resync ->
                            True

                        EventStream.Opened ->
                            True

                        _ ->
                            False
            in
            if changesFiles then
                searchFor search

            else
                ( model, Cmd.none, Nothing )

        ( GotResults request text result, Open search ) ->
            if request == search.request then
                ( Open { search | results = Just ( text, result ), isSearching = False, highlighted = 0 }, Cmd.none, Nothing )

            else
                ( model, Cmd.none, Nothing )

        ( Highlighted index, Open search ) ->
            ( Open { search | highlighted = index }, Cmd.none, Nothing )

        ( KeyPressed Down, Open search ) ->
            ( Open { search | highlighted = min (List.length (found search) - 1) (search.highlighted + 1) |> max 0 }, Cmd.none, Nothing )

        ( KeyPressed Up, Open search ) ->
            ( Open { search | highlighted = max 0 (search.highlighted - 1) }, Cmd.none, Nothing )

        ( KeyPressed Enter, Open search ) ->
            case List.drop search.highlighted (found search) |> List.head of
                Just file ->
                    ( model, Cmd.none, Just (Push (Route.MediaFile file.id)) )

                Nothing ->
                    ( model, Cmd.none, Nothing )

        ( _, Closed _ ) ->
            -- A late answer, or a key, after it closed.
            ( model, Cmd.none, Nothing )


{-| Whether what's shown answers the text in the box, without an error, and
nothing newer is on its way: then there's no need to search.
-}
hasAnswer : Search -> Bool
hasAnswer search =
    case search.results of
        Just ( text, Ok _ ) ->
            text == String.trim search.text && not search.isSearching

        _ ->
            False


{-| Searches for the text in the box, superseding any search on its way. A
blank one is no search.
-}
searchFor : Search -> ( Model, Cmd Msg, Maybe Navigation )
searchFor search =
    let
        text =
            String.trim search.text

        request =
            search.request + 1
    in
    if String.isEmpty text then
        ( Open { search | request = request, results = Nothing, isSearching = False, highlighted = 0 }, Cmd.none, Nothing )

    else
        ( Open { search | request = request, isSearching = True }
        , MediaFile.list { text = text, libraryId = Nothing, probeFailed = Nothing }
            { page = 1, pageSize = pageSize }
            (GotResults request text)
        , Nothing
        )


{-| The results shown.
-}
found : Search -> List Summary
found search =
    case search.results of
        Just ( _, Ok page ) ->
            page.results

        _ ->
            []



-- VIEW


view : Preferences -> Model -> Html Msg
view preferences model =
    case model of
        Closed _ ->
            text ""

        Open search ->
            node "lux-modal"
                []
                [ node "dialog"
                    [ attribute "aria-label" "Search media files"
                    , on "close" (Decode.succeed Dismissed)
                    , class "mx-auto mt-[15vh] w-full max-w-2xl overflow-hidden rounded-xl bg-white p-0 shadow-2xl ring-1 ring-black/5 backdrop:bg-gray-500/75"
                    ]
                    [ searchBox search
                    , viewResults search
                    , footer preferences search
                    ]
                ]


searchBox : Search -> Html Msg
searchBox search =
    div [ class "grid grid-cols-1 border-b border-gray-100" ]
        [ label [ for "palette-search", class "sr-only" ] [ text "Search media files" ]
        , input
            [ id "palette-search"
            , type_ "text"
            , autofocus True
            , value search.text
            , onInput TextChanged
            , preventDefaultOn "keydown" keyDecoder
            , placeholder "Search media files…"
            , attribute "role" "combobox"
            , attribute "aria-expanded" (boolAttribute (not (List.isEmpty (found search))))
            , attribute "aria-controls" "palette-results"
            , attribute "aria-autocomplete" "list"
            , attribute "autocomplete" "off"
            , attribute "spellcheck" "false"
            , case List.drop search.highlighted (found search) |> List.head of
                Just _ ->
                    attribute "aria-activedescendant" (optionId search.highlighted)

                Nothing ->
                    class ""
            , class "col-start-1 row-start-1 h-12 w-full border-0 bg-transparent pr-4 pl-11 text-base text-gray-900 outline-hidden placeholder:text-gray-400 sm:text-sm"
            ]
            []
        , Icon.view "pointer-events-none col-start-1 row-start-1 ml-4 size-5 self-center text-gray-400" Icon.search
        ]


{-| The keys that move through the results, but none while an input method
is composing a character: its own candidates take the arrows and Enter.
-}
keyDecoder : Decode.Decoder ( Msg, Bool )
keyDecoder =
    Decode.map2 Tuple.pair
        (Decode.field "key" Decode.string)
        (Decode.field "isComposing" Decode.bool)
        |> Decode.andThen
            (\( key, isComposing ) ->
                case ( key, isComposing ) of
                    ( "ArrowDown", False ) ->
                        Decode.succeed ( KeyPressed Down, True )

                    ( "ArrowUp", False ) ->
                        Decode.succeed ( KeyPressed Up, True )

                    ( "Enter", False ) ->
                        Decode.succeed ( KeyPressed Enter, True )

                    _ ->
                        Decode.fail "not a key the palette handles"
            )


viewResults : Search -> Html Msg
viewResults search =
    case search.results of
        Nothing ->
            if search.isSearching then
                text ""

            else
                p [ class "px-6 py-10 text-center text-sm text-gray-500" ]
                    [ text "Search by any words in a file's name or path." ]

        Just ( _, Err error ) ->
            p [ attribute "role" "alert", class "px-6 py-10 text-center text-sm text-red-700" ]
                [ text ("Couldn't search: " ++ Api.describeError error) ]

        Just ( text_, Ok page ) ->
            if List.isEmpty page.results then
                p [ class "px-6 py-10 text-center text-sm text-gray-500" ]
                    [ text ("No files match “" ++ text_ ++ "”.") ]

            else
                ul
                    [ id "palette-results"
                    , attribute "role" "listbox"

                    -- No scrolling: there are at most `pageSize` results, so
                    -- the highlighted one is always in view.
                    , class "py-2"
                    , classList [ ( "opacity-60", search.isSearching ) ]
                    ]
                    (List.indexedMap (viewResult search.highlighted) page.results)


viewResult : Int -> Int -> Summary -> Html Msg
viewResult highlighted index file =
    let
        isHighlighted =
            index == highlighted
    in
    li
        [ id (optionId index)
        , attribute "role" "option"
        , attribute "aria-selected" (boolAttribute isHighlighted)
        , onMouseEnter (Highlighted index)
        ]
        [ a
            [ Route.href (Route.MediaFile file.id)
            , attribute "tabindex" "-1"
            , class "flex items-center gap-x-4 px-4 py-2.5"
            , classList [ ( "bg-indigo-600 text-white", isHighlighted ) ]
            ]
            [ Icon.view
                (if isHighlighted then
                    "size-5 flex-none text-white"

                 else
                    "size-5 flex-none text-gray-400"
                )
                Icon.mediaFiles
            , div [ class "min-w-0 flex-auto" ]
                [ p
                    [ class "truncate text-sm font-medium"
                    , classList [ ( "text-gray-900", not isHighlighted ) ]
                    ]
                    [ text file.displayName ]
                , p
                    [ class "truncate text-xs"
                    , classList [ ( "text-indigo-100", isHighlighted ), ( "text-gray-500", not isHighlighted ) ]
                    ]
                    [ text (details file) ]
                ]
            ]
        ]


{-| "Movies · 2160p · Dolby Vision · HEVC · TrueHD · Dolby Atmos · 7.1"
-}
details : Summary -> String
details file =
    case file.probeError of
        Just _ ->
            file.libraryName ++ " · Probe failed"

        Nothing ->
            [ Just file.libraryName
            , Maybe.map Ui.MediaFile.videoSummary file.video
            , Maybe.map Ui.MediaFile.audioSummary file.audio
            ]
                |> List.filterMap identity
                |> String.join " · "


footer : Preferences -> Search -> Html Msg
footer preferences search =
    div [ class "flex items-center justify-between gap-x-4 border-t border-gray-100 bg-gray-50 px-4 py-2.5 text-xs text-gray-500" ]
        [ span [ class "flex items-center gap-x-3" ]
            [ hint [ "↑", "↓" ] "to choose"
            , hint [ "↵" ] "to open"
            , hint [ "esc" ] "to close"
            ]
        , case search.results of
            Just ( text_, Ok page ) ->
                if page.total > List.length page.results then
                    a
                        [ Route.href (Route.MediaFiles { filter = { text = text_, libraryId = Nothing, probeFailed = Nothing }, page = 1 })
                        , class "font-semibold text-indigo-600 hover:text-indigo-500"
                        ]
                        [ text ("See all " ++ Format.count preferences page.total ++ " results") ]

                else
                    text ""

            _ ->
                text ""
        ]


hint : List String -> String -> Html msg
hint keys description =
    span [ class "flex items-center gap-x-1" ]
        (List.map (\key -> kbd [ class "rounded-sm border border-gray-300 bg-white px-1 font-sans text-[0.7rem] text-gray-600" ] [ text key ]) keys
            ++ [ text description ]
        )


optionId : Int -> String
optionId index =
    "palette-result-" ++ String.fromInt index


boolAttribute : Bool -> String
boolAttribute bool =
    if bool then
        "true"

    else
        "false"
