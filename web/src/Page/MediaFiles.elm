module Page.MediaFiles exposing (Model, Msg(..), init, changed, subscriptions, update, view)

{-| The media files the scans found, a page at a time: by name, or searched
for, best match first, and narrowed to a library or to the files whose probe
failed.

Everything the page shows is in its URL, so Back returns to the previous
search, filter or page. Choosing a filter or a page adds to the browser's
history; typing a search adds once, when the search starts, and then changes
that entry as the search is refined, so Back doesn't step through each word.
The page asks `Main` to navigate, and `Main` tells it when the URL has changed
(`changed`); only then does it fetch.

@docs Model, Msg, init, changed, subscriptions, update, view

-}

import Api
import Api.Event as Event
import Api.Library as Library exposing (Library)
import Api.MediaFile as MediaFile exposing (Summary)
import Api.Preferences exposing (Preferences)
import EventStream
import Format
import Html exposing (Html, a, div, form, input, label, option, p, select, span, table, td, text, th, thead, tr)
import Html.Attributes exposing (attribute, class, classList, for, id, placeholder, selected, type_, value)
import Html.Events exposing (onInput, onSubmit)
import Html.Keyed
import Process
import Remote exposing (Remote(..))
import Route exposing (MediaQuery, Navigation(..), Route)
import Task
import Ui.Button as Button
import Ui.MediaFile
import Ui.Page
import Ui.Pagination



-- MODEL


type alias Model =
    { -- What's shown: the URL's.
      query : MediaQuery

    -- The search box, which runs ahead of the URL while the user types.
    , text : String

    -- Counts keystrokes, so that only a pause after the last one searches.
    , keystrokes : Int

    -- The query the page last asked `Main` to go to. When the URL changes
    -- to it, the search box is left alone: the user may be typing on. When
    -- it changes to another (Back), the box shows that one's search.
    , asked : Maybe MediaQuery
    , files : Remote (Api.Page Summary)

    -- The query `files` answers. While the next one's answer is on its way,
    -- the old files stay, but their pages aren't offered: they'd mix the old
    -- page number with the new query.
    , filesQuery : Maybe MediaQuery

    -- Counts the requests for files. Only the latest one's answer is taken.
    , filesRequest : Int
    , isFetching : Bool

    -- For the library filter, counted the same way.
    , libraries : Remote (List Library)
    , librariesRequest : Int
    }


pageSize : Int
pageSize =
    50


{-| How long typing has to pause for, in milliseconds, before the search
runs.
-}
typingPause : Float
typingPause =
    300


init : MediaQuery -> ( Model, Cmd Msg )
init query =
    fetchAll
        { query = query
        , text = query.filter.text
        , keystrokes = 0
        , asked = Nothing
        , files = Loading
        , filesQuery = Nothing
        , filesRequest = 0
        , isFetching = False
        , libraries = Loading
        , librariesRequest = 0
        }


{-| The URL changed to another query while the page is shown.
-}
changed : MediaQuery -> Model -> ( Model, Cmd Msg )
changed query model =
    if query == model.query then
        ( model, Cmd.none )

    else
        fetch
            { model
                | query = query
                , text =
                    if model.asked == Just query then
                        model.text

                    else
                        query.filter.text
                , asked = Nothing
            }


{-| Asks for the query's files, superseding any request still on its way.
What's shown stays, dimmed, until the answer arrives.
-}
fetch : Model -> ( Model, Cmd Msg )
fetch model =
    let
        number =
            model.filesRequest + 1
    in
    ( { model | filesRequest = number, isFetching = True }
    , MediaFile.list model.query.filter { page = model.query.page, pageSize = pageSize } (GotFiles number)
    )


{-| Asks for the files and the libraries to choose from.
-}
fetchAll : Model -> ( Model, Cmd Msg )
fetchAll model =
    let
        ( fetching, filesCmd ) =
            fetch model

        number =
            model.librariesRequest + 1
    in
    ( { fetching | librariesRequest = number }
    , Cmd.batch [ filesCmd, Library.list (GotLibraries number) ]
    )


subscriptions : Sub Msg
subscriptions =
    EventStream.listen StreamUpdated



-- UPDATE


type Msg
    = GotFiles Int (Result Api.Error (Api.Page Summary))
    | GotLibraries Int (Result Api.Error (List Library))
    | TextChanged String
    | TypingPaused Int
    | SearchSubmitted
    | LibraryChosen String
    | ProbeChosen String
    | ReloadClicked
    | StreamUpdated EventStream.Message


{-| With where to go, if anywhere.
-}
update : Msg -> Model -> ( Model, Cmd Msg, Maybe Navigation )
update msg model =
    case msg of
        GotFiles number result ->
            if number == model.filesRequest then
                ( { model | isFetching = False, files = Remote.fromResult result, filesQuery = Just model.query }
                , Cmd.none
                , Nothing
                )

            else
                ( model, Cmd.none, Nothing )

        GotLibraries number result ->
            case ( number == model.librariesRequest, result, model.libraries ) of
                ( False, _, _ ) ->
                    ( model, Cmd.none, Nothing )

                ( True, Err _, Loaded _ ) ->
                    -- The ones known are better than none.
                    ( model, Cmd.none, Nothing )

                ( True, _, _ ) ->
                    ( { model | libraries = Remote.fromResult result }, Cmd.none, Nothing )

        TextChanged text ->
            let
                keystrokes =
                    model.keystrokes + 1
            in
            ( { model | text = text, keystrokes = keystrokes }
            , Process.sleep typingPause |> Task.perform (\_ -> TypingPaused keystrokes)
            , Nothing
            )

        TypingPaused keystrokes ->
            if keystrokes == model.keystrokes then
                search model

            else
                ( model, Cmd.none, Nothing )

        SearchSubmitted ->
            search { model | keystrokes = model.keystrokes + 1 }

        LibraryChosen value ->
            let
                filter =
                    model.query.filter
            in
            go Push { filter | libraryId = libraryFromValue value } model

        ProbeChosen value ->
            let
                filter =
                    model.query.filter
            in
            go Push { filter | probeFailed = probeFromValue value } model

        ReloadClicked ->
            let
                ( fetching, cmd ) =
                    fetchAll { model | files = Loading }
            in
            ( fetching, cmd, Nothing )

        StreamUpdated message ->
            let
                ( fetching, cmd ) =
                    case message of
                        EventStream.Received Event.LibraryScanFinished ->
                            fetch model

                        EventStream.Received (Event.ScanFinished _) ->
                            fetch model

                        -- Catching up: libraries may have changed too.
                        EventStream.Received Event.Resync ->
                            fetchAll model

                        EventStream.Opened ->
                            fetchAll model

                        _ ->
                            ( model, Cmd.none )
            in
            ( fetching, cmd, Nothing )


{-| Searches for what's in the box, if that's not what's shown. A new search
adds to the history; refining one replaces it.
-}
search : Model -> ( Model, Cmd Msg, Maybe Navigation )
search model =
    let
        filter =
            model.query.filter

        text =
            String.trim model.text
    in
    if text == filter.text then
        ( model, Cmd.none, Nothing )

    else if String.isEmpty filter.text then
        go Push { filter | text = text } model

    else
        go Replace { filter | text = text } model


{-| Asks to show the filter's first page.
-}
go : (Route -> Navigation) -> MediaFile.Filter -> Model -> ( Model, Cmd Msg, Maybe Navigation )
go how filter model =
    let
        query =
            { filter = filter, page = 1 }
    in
    if query == model.query then
        ( model, Cmd.none, Nothing )

    else
        ( { model | asked = Just query }, Cmd.none, Just (how (Route.MediaFiles query)) )


libraryFromValue : String -> Maybe Library.Id
libraryFromValue value =
    if String.isEmpty value then
        Nothing

    else
        Just (Library.idFromUrl value)


probeFromValue : String -> Maybe Bool
probeFromValue value =
    case value of
        "failed" ->
            Just True

        "probed" ->
            Just False

        _ ->
            Nothing



-- VIEW


view : Preferences -> Model -> Html Msg
view preferences model =
    div []
        [ Ui.Page.header
            { title = "Media files"
            , description = Just "Every file the scans found. Search by any words in a file's name or path."
            , actions = []
            }
        , toolbar model
        , div [ class "mt-6" ] [ viewFiles preferences model ]
        ]


toolbar : Model -> Html Msg
toolbar model =
    form [ class "mt-6 flex items-end gap-x-4", onSubmit SearchSubmitted, attribute "role" "search" ]
        [ div [ class "min-w-0 flex-1" ]
            [ label [ for "media-search", class "sr-only" ] [ text "Search" ]
            , input
                [ id "media-search"
                , type_ "search"
                , value model.text
                , onInput TextChanged
                , placeholder "Search files…"
                , attribute "autocomplete" "off"
                , attribute "spellcheck" "false"
                , class "block w-full rounded-md bg-white px-3 py-1.5 text-base text-gray-900 outline-1 -outline-offset-1 outline-gray-300 placeholder:text-gray-400 focus:outline-2 focus:-outline-offset-2 focus:outline-indigo-600 sm:text-sm/6"
                ]
                []
            ]
        , filterSelect
            { id = "media-library"
            , label = "Library"
            , value = Maybe.withDefault "" (Maybe.map Library.idToString model.query.filter.libraryId)
            , options = ( "", "All libraries" ) :: libraryOptions model
            , onChange = LibraryChosen
            }
        , filterSelect
            { id = "media-probe"
            , label = "Probe"
            , value =
                case model.query.filter.probeFailed of
                    Just True ->
                        "failed"

                    Just False ->
                        "probed"

                    Nothing ->
                        ""
            , options = [ ( "", "Any probe" ), ( "probed", "Probed" ), ( "failed", "Probe failed" ) ]
            , onChange = ProbeChosen
            }
        ]


{-| The libraries to choose from. One in the URL that isn't among them (it was
removed, or they haven't loaded) is still shown as chosen.
-}
libraryOptions : Model -> List ( String, String )
libraryOptions model =
    let
        known =
            case model.libraries of
                Loaded libraries ->
                    List.map (\library -> ( Library.idToString library.id, library.name )) libraries

                _ ->
                    []
    in
    case model.query.filter.libraryId of
        Just chosen ->
            if List.any (\( id, _ ) -> id == Library.idToString chosen) known then
                known

            else
                known ++ [ ( Library.idToString chosen, nameFromFiles chosen model ) ]

        Nothing ->
            known


nameFromFiles : Library.Id -> Model -> String
nameFromFiles library model =
    case model.files of
        Loaded page ->
            page.results
                |> List.filter (\file -> file.libraryId == library)
                |> List.head
                |> Maybe.map .libraryName
                |> Maybe.withDefault "This library"

        _ ->
            "This library"


filterSelect : { id : String, label : String, value : String, options : List ( String, String ), onChange : String -> msg } -> Html msg
filterSelect config =
    div []
        [ label [ for config.id, class "sr-only" ] [ text config.label ]
        , select
            [ id config.id
            , onInput config.onChange
            , class "block rounded-md bg-white py-1.5 pr-8 pl-3 text-base text-gray-900 outline-1 -outline-offset-1 outline-gray-300 focus:outline-2 focus:-outline-offset-2 focus:outline-indigo-600 sm:text-sm/6"
            ]
            (List.map
                (\( optionValue, optionLabel ) ->
                    option [ value optionValue, selected (optionValue == config.value) ] [ text optionLabel ]
                )
                config.options
            )
        ]


viewFiles : Preferences -> Model -> Html Msg
viewFiles preferences model =
    case model.files of
        Loading ->
            p [ class "text-sm text-gray-500" ] [ text "Loading the files…" ]

        Failed error ->
            Ui.Page.errorBanner ("Couldn't load the files: " ++ Api.describeError error)
                [ Button.view Button.Secondary [ Html.Events.onClick ReloadClicked ] "Try again" ]

        Loaded page ->
            if page.total == 0 then
                Ui.Page.empty (nothingFound model.query)

            else
                div [ classList [ ( "opacity-60 transition-opacity", model.isFetching ) ] ]
                    [ if List.isEmpty page.results then
                        -- Past the end: the list shrank, or the URL was typed.
                        Ui.Page.empty "There are no files on this page."

                      else
                        fileTable preferences page.results
                    , if model.filesQuery == Just model.query then
                        Ui.Pagination.view preferences
                            { toRoute = \number -> Route.MediaFiles { filter = model.query.filter, page = number }
                            , total = fileCount preferences
                            }
                            page

                      else
                        text ""
                    ]


nothingFound : MediaQuery -> String
nothingFound { filter } =
    let
        isFiltered =
            filter.libraryId /= Nothing || filter.probeFailed /= Nothing
    in
    case ( String.isEmpty filter.text, isFiltered ) of
        ( False, False ) ->
            "No files match “" ++ filter.text ++ "”."

        ( False, True ) ->
            "No files match “" ++ filter.text ++ "” with these filters."

        ( True, True ) ->
            "No files match these filters."

        ( True, False ) ->
            "No media files yet. Add a library and scan it from the Libraries page."


fileCount : Preferences -> Int -> String
fileCount preferences n =
    if n == 1 then
        "1 file"

    else
        Format.count preferences n ++ " files"


fileTable : Preferences -> List Summary -> Html msg
fileTable preferences files =
    div [ class "overflow-hidden rounded-lg bg-white shadow-xs ring-1 ring-gray-900/5" ]
        [ table [ class "min-w-full table-fixed divide-y divide-gray-200 text-left text-sm" ]
            [ thead []
                [ tr []
                    [ heading "w-[40%] pl-6" "Name"
                    , heading "w-[12%]" "Library"
                    , heading "w-[28%]" "Video and audio"
                    , heading "w-[10%] text-right" "Size"
                    , heading "w-[10%] pr-6 text-right" "Duration"
                    ]
                ]
            , -- Keyed by file: the list changes under the user as scans finish.
              Html.Keyed.node "tbody"
                [ class "divide-y divide-gray-100" ]
                (List.map (\file -> ( MediaFile.idToString file.id, fileRow preferences file )) files)
            ]
        ]


heading : String -> String -> Html msg
heading classes name =
    th [ attribute "scope" "col", class "px-3 py-3 font-semibold text-gray-900", class classes ] [ text name ]


fileRow : Preferences -> Summary -> Html msg
fileRow preferences file =
    tr [ class "hover:bg-gray-50" ]
        [ td [ class "max-w-0 py-3 pr-3 pl-6" ]
            [ a
                [ Route.href (Route.MediaFile file.id)
                , class "block truncate font-medium text-gray-900 hover:text-indigo-600 hover:underline"
                ]
                [ text file.displayName ]
            , span [ class "mt-0.5 block truncate font-mono text-xs text-gray-500", Html.Attributes.title file.path ] [ text file.path ]
            ]
        , td [ class "max-w-0 truncate px-3 py-3 text-gray-700" ] [ text file.libraryName ]
        , td [ class "max-w-0 px-3 py-3 text-gray-700" ] (Ui.MediaFile.formats file)
        , td [ class "px-3 py-3 text-right whitespace-nowrap text-gray-700" ] [ text (Format.size preferences file.sizeBytes) ]
        , td [ class "py-3 pr-6 pl-3 text-right whitespace-nowrap text-gray-700" ]
            [ text (Maybe.map Format.duration file.durationMs |> Maybe.withDefault "—") ]
        ]
