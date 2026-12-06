module Page.MediaFilesTest exposing (suite)

import Api
import Api.Library as Library
import Api.MediaFile as MediaFile
import EventStream
import Expect
import Page.MediaFiles as MediaFiles exposing (Msg(..))
import Remote
import Route exposing (MediaQuery, Navigation(..), Route(..))
import Test exposing (Test, describe, test)


suite : Test
suite =
    describe "Page.MediaFiles"
        [ describe "typing"
            [ test "a pause after typing starts a search, as a new history entry" <|
                \_ ->
                    open everything
                        |> typing "dune "
                        |> pause 1
                        |> navigation
                        |> Expect.equal (Just (Push (MediaFiles (query "dune" 1))))
            , test "refining a search changes its history entry" <|
                \_ ->
                    open (query "dune" 1)
                        |> typing "dune 2021"
                        |> pause 1
                        |> navigation
                        |> Expect.equal (Just (Replace (MediaFiles (query "dune 2021" 1))))
            , test "only the pause after the last keystroke searches" <|
                \_ ->
                    open everything
                        |> typing "d"
                        |> typing "du"
                        |> pause 2
                        |> navigation
                        |> Expect.equal Nothing
            , test "a search that's shown already goes nowhere" <|
                \_ ->
                    open (query "dune" 3)
                        |> typing " dune"
                        |> pause 1
                        |> navigation
                        |> Expect.equal Nothing
            , test "Enter searches at once, from the first page" <|
                \_ ->
                    open (query "heat" 4)
                        |> typing "dune"
                        |> step SearchSubmitted
                        |> navigation
                        |> Expect.equal (Just (Replace (MediaFiles (query "dune" 1))))
            , test "the pause after Enter doesn't search again" <|
                \_ ->
                    open everything
                        |> typing "dune"
                        |> step SearchSubmitted
                        |> pause 2
                        |> navigation
                        |> Expect.equal Nothing
            ]
        , describe "filters"
            [ test "choosing one is a new history entry, from the first page, keeping the search" <|
                \_ ->
                    open (query "dune" 3)
                        |> step (LibraryChosen (Library.idToString movies))
                        |> navigation
                        |> Expect.equal
                            (Just (Push (MediaFiles { filter = { text = "dune", libraryId = Just movies, probeFailed = Nothing }, page = 1 })))
            , test "the probe filter" <|
                \_ ->
                    [ "failed", "probed", "" ]
                        |> List.map (\value -> open everything |> step (ProbeChosen value) |> navigation)
                        |> Expect.equal
                            [ Just (Push (MediaFiles { filter = { text = "", libraryId = Nothing, probeFailed = Just True }, page = 1 }))
                            , Just (Push (MediaFiles { filter = { text = "", libraryId = Nothing, probeFailed = Just False }, page = 1 }))
                            , Nothing
                            ]
            ]
        , describe "when the URL changes"
            [ test "to the search the page asked for, the search box is left as it is" <|
                \_ ->
                    open everything
                        |> typing "dune"
                        |> pause 1
                        |> typing "dune 20"
                        |> changed (query "dune" 1)
                        |> model
                        |> .text
                        |> Expect.equal "dune 20"
            , test "to another (Back), the search box shows its search" <|
                \_ ->
                    open (query "dune" 1)
                        |> typing "dune 20"
                        |> changed everything
                        |> model
                        |> Expect.all
                            [ .text >> Expect.equal ""
                            , .query >> Expect.equal everything
                            ]
            ]
        , test "pages aren't offered for the old files while the new query's are on their way" <|
            \_ ->
                open everything
                    |> step (GotFiles 1 (Ok emptyPage))
                    |> changed (query "dune" 1)
                    |> model
                    |> Expect.all
                        [ .filesQuery >> Expect.equal (Just everything)
                        , .query >> Expect.equal (query "dune" 1)
                        ]
        , test "the new query's answer is its own" <|
            \_ ->
                open everything
                    |> changed (query "dune" 1)
                    |> step (GotFiles 2 (Ok emptyPage))
                    |> model
                    |> .filesQuery
                    |> Expect.equal (Just (query "dune" 1))
        , test "catching up asks for the libraries again, and drops the earlier answer" <|
            \_ ->
                open everything
                    |> step (StreamUpdated EventStream.Opened)
                    |> step (GotLibraries 1 (Err Api.Unreachable))
                    |> model
                    |> Expect.all
                        [ .librariesRequest >> Expect.equal 2
                        , .libraries >> Expect.equal Remote.Loading
                        ]
        , test "only the latest request's answer is taken" <|
            \_ ->
                open everything
                    |> changed (query "dune" 1)
                    |> step (GotFiles 1 (Err Api.Unreachable))
                    |> model
                    |> .files
                    |> Expect.equal Remote.Loading
        ]



-- HELPERS


type alias Step =
    ( MediaFiles.Model, Maybe Navigation )


everything : MediaQuery
everything =
    { filter = MediaFile.noFilter, page = 1 }


query : String -> Int -> MediaQuery
query text page =
    { filter = { text = text, libraryId = Nothing, probeFailed = Nothing }, page = page }


emptyPage : Api.Page MediaFile.Summary
emptyPage =
    { results = [], total = 0, page = 1, pageSize = 50 }


movies : Library.Id
movies =
    Library.idFromUrl "01938f2a-6c40-7d1e-9b6a-3f0c2d8e4a51"


open : MediaQuery -> Step
open shown =
    ( Tuple.first (MediaFiles.init shown), Nothing )


step : Msg -> Step -> Step
step msg ( current, _ ) =
    let
        ( next, _, navigation_ ) =
            MediaFiles.update msg current
    in
    ( next, navigation_ )


typing : String -> Step -> Step
typing text =
    step (TextChanged text)


{-| The pause after the keystroke `back` keystrokes before the last (1 is
the last).
-}
pause : Int -> Step -> Step
pause back (( current, _ ) as state) =
    step (TypingPaused (current.keystrokes - back + 1)) state


changed : MediaQuery -> Step -> Step
changed shown ( current, _ ) =
    ( Tuple.first (MediaFiles.changed shown current), Nothing )


model : Step -> MediaFiles.Model
model =
    Tuple.first


navigation : Step -> Maybe Navigation
navigation =
    Tuple.second
