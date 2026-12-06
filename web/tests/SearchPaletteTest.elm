module SearchPaletteTest exposing (suite)

import Api
import Api.MediaFile as MediaFile exposing (Summary)
import ContractFixtures
import EventStream
import Expect
import Json.Decode as Decode
import Route exposing (Navigation(..), Route(..))
import SearchPalette exposing (Key(..), Model(..), Msg(..))
import Test exposing (Test, describe, test)


suite : Test
suite =
    describe "SearchPalette"
        [ test "opens empty" <|
            \_ ->
                SearchPalette.closed
                    |> SearchPalette.open
                    |> search
                    |> Maybe.map (\open -> ( open.text, open.results ))
                    |> Expect.equal (Just ( "", Nothing ))
        , test "the shortcut leaves an open palette as it is" <|
            \_ ->
                opened
                    |> typing "dune"
                    |> step ShortcutPressed
                    |> search
                    |> Maybe.map .text
                    |> Expect.equal (Just "dune")
        , test "a pause after typing searches" <|
            \_ ->
                opened
                    |> typing "dune"
                    |> pause
                    |> search
                    |> Maybe.map (\open -> ( open.isSearching, open.request ))
                    |> Expect.equal (Just ( True, 1 ))
        , test "blank text searches for nothing, and drops the answer on its way" <|
            \_ ->
                opened
                    |> typing "dune"
                    |> pause
                    |> typing "  "
                    |> pause
                    |> answer 1 "dune"
                    |> search
                    |> Maybe.map (\open -> ( open.isSearching, open.results ))
                    |> Expect.equal (Just ( False, Nothing ))
        , test "an answer to an earlier search is dropped" <|
            \_ ->
                opened
                    |> typing "du"
                    |> pause
                    |> typing "dune"
                    |> pause
                    |> answer 1 "du"
                    |> search
                    |> Maybe.map .results
                    |> Expect.equal (Just Nothing)
        , describe "the keys"
            [ test "Enter opens the first result" <|
                \_ ->
                    found
                        |> navigating (KeyPressed Enter)
                        |> Expect.equal (Just (Push (MediaFile (nth 0))))
            , test "Down then Enter opens the second" <|
                \_ ->
                    found
                        |> step (KeyPressed Down)
                        |> navigating (KeyPressed Enter)
                        |> Expect.equal (Just (Push (MediaFile (nth 1))))
            , test "Down stops at the last, Up at the first" <|
                \_ ->
                    [ found |> step (KeyPressed Down) |> step (KeyPressed Down) |> step (KeyPressed Down)
                    , found |> step (KeyPressed Down) |> step (KeyPressed Up) |> step (KeyPressed Up)
                    ]
                        |> List.map (search >> Maybe.map .highlighted)
                        |> Expect.equal [ Just 1, Just 0 ]
            , test "new results start from the first" <|
                \_ ->
                    found
                        |> step (KeyPressed Down)
                        |> typing "dune 2021"
                        |> pause
                        |> answer 2 "dune 2021"
                        |> search
                        |> Maybe.map .highlighted
                        |> Expect.equal (Just 0)
            , test "Enter without results goes nowhere" <|
                \_ ->
                    opened
                        |> navigating (KeyPressed Enter)
                        |> Expect.equal Nothing
            ]
        , test "an answer after it closed leaves it closed" <|
            \_ ->
                opened
                    |> typing "dune"
                    |> pause
                    |> step Dismissed
                    |> answer 1 "dune"
                    |> search
                    |> Expect.equal Nothing
        , test "an answer from an earlier opening is dropped" <|
            \_ ->
                opened
                    |> typing "dune"
                    |> pause
                    |> step Dismissed
                    |> step ShortcutPressed
                    |> typing "heat"
                    |> pause
                    |> answer 1 "dune"
                    |> search
                    |> Maybe.map (\open -> ( open.results, open.isSearching ))
                    |> Expect.equal (Just ( Nothing, True ))
        , test "a pause from an earlier opening doesn't search" <|
            \_ ->
                opened
                    |> typing "dune"
                    |> SearchPalette.close
                    |> SearchPalette.open
                    |> typing "heat"
                    |> step (TypingPaused 1)
                    |> search
                    |> Maybe.map .isSearching
                    |> Expect.equal (Just False)
        , test "the same text searches again if its search failed" <|
            \_ ->
                opened
                    |> typing "dune"
                    |> pause
                    |> step (GotResults 1 "dune" (Err Api.Unreachable))
                    |> typing "dune"
                    |> pause
                    |> search
                    |> Maybe.map .isSearching
                    |> Expect.equal (Just True)
        , test "the same text doesn't search again if its search worked" <|
            \_ ->
                found
                    |> typing "dune"
                    |> pause
                    |> search
                    |> Maybe.map .isSearching
                    |> Expect.equal (Just False)
        , test "a finished scan searches again" <|
            \_ ->
                found
                    |> step (StreamUpdated EventStream.Opened)
                    |> search
                    |> Maybe.map (\open -> ( open.isSearching, open.request ))
                    |> Expect.equal (Just ( True, 2 ))
        ]



-- HELPERS


opened : Model
opened =
    SearchPalette.open SearchPalette.closed


{-| Open, with the two files of the contract's page of media files.
-}
found : Model
found =
    opened
        |> typing "dune"
        |> pause
        |> answer 1 "dune"


results : Api.Page Summary
results =
    Decode.decodeString (Api.pageDecoder MediaFile.summaryDecoder) ContractFixtures.mediaFiles
        |> Result.withDefault { results = [], total = 0, page = 1, pageSize = 50 }


nth : Int -> MediaFile.Id
nth index =
    case List.drop index results.results of
        file :: _ ->
            file.id

        [] ->
            MediaFile.idFromUrl "missing"


search : Model -> Maybe SearchPalette.Search
search model =
    case model of
        Open open ->
            Just open

        Closed _ ->
            Nothing


step : Msg -> Model -> Model
step msg model =
    let
        ( next, _, _ ) =
            SearchPalette.update msg model
    in
    next


navigating : Msg -> Model -> Maybe Navigation
navigating msg model =
    let
        ( _, _, navigation ) =
            SearchPalette.update msg model
    in
    navigation


typing : String -> Model -> Model
typing text =
    step (TextChanged text)


{-| The pause after the last keystroke.
-}
pause : Model -> Model
pause model =
    step (TypingPaused (Maybe.withDefault 0 (Maybe.map .keystrokes (search model)))) model


answer : Int -> String -> Model -> Model
answer request text =
    step (GotResults request text (Ok results))
