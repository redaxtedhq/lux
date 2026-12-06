module Page.Audit exposing (Model, Msg, goTo, init, subscriptions, update, view)

{-| One audit: what it checks, and the files that break it, a page at a time.
The page number is in the URL, so the browser's Back goes to the previous
page of findings. When a run of the audits completes, or a scan finishes (it
may remove files, which takes their findings with them), the page fetches both
again.
-}

import Api
import Api.Audit as Audit exposing (Audit, Finding)
import Api.Event as Event
import Api.Preferences exposing (Preferences)
import EventStream
import Format
import Html exposing (Html, a, div, li, nav, p, span, text, ul)
import Html.Attributes exposing (attribute, class)
import Html.Events exposing (onClick)
import Remote exposing (Remote(..))
import Route
import Ui.Audit
import Ui.Button as Button
import Ui.Icon as Icon
import Ui.Page



-- MODEL


type alias Model =
    { slug : String
    , page : Int
    , audit : Remote Audit
    , findings : Remote (Api.Page Finding)

    -- Count the requests for each. A response is taken only if it answers
    -- the latest, so an older one can't undo a newer one. (`Main` drops
    -- responses for an earlier visit to the page.)
    , auditRequest : Int
    , findingsRequest : Int
    }


init : { slug : String, page : Int } -> ( Model, Cmd Msg )
init { slug, page } =
    fetch { slug = slug, page = page, audit = Loading, findings = Loading, auditRequest = 0, findingsRequest = 0 }


{-| Shows another page of the same audit's findings.
-}
goTo : Int -> Model -> ( Model, Cmd Msg )
goTo page model =
    fetchFindings { model | page = page, findings = Loading }


{-| Asks for the audit and the page of findings, superseding any request
still on its way. What's shown stays until the answers arrive.
-}
fetch : Model -> ( Model, Cmd Msg )
fetch model =
    let
        number =
            model.auditRequest + 1

        ( fetching, findingsCmd ) =
            fetchFindings { model | auditRequest = number }
    in
    ( fetching, Cmd.batch [ Audit.get model.slug (GotAudit number), findingsCmd ] )


fetchFindings : Model -> ( Model, Cmd Msg )
fetchFindings model =
    let
        number =
            model.findingsRequest + 1
    in
    ( { model | findingsRequest = number }
    , Audit.findings model.slug model.page (GotFindings number)
    )


{-| The event stream, which says when what the page shows has changed.
-}
subscriptions : Sub Msg
subscriptions =
    EventStream.listen StreamUpdated



-- UPDATE


type Msg
    = GotAudit Int (Result Api.Error Audit)
    | GotFindings Int (Result Api.Error (Api.Page Finding))
    | ReloadClicked
    | StreamUpdated EventStream.Message


update : Msg -> Model -> ( Model, Cmd Msg )
update msg model =
    case msg of
        GotAudit number result ->
            if number == model.auditRequest then
                ( { model | audit = Remote.fromResult result }, Cmd.none )

            else
                ( model, Cmd.none )

        GotFindings number result ->
            if number == model.findingsRequest then
                ( { model | findings = Remote.fromResult result }, Cmd.none )

            else
                ( model, Cmd.none )

        ReloadClicked ->
            fetch { model | audit = Loading, findings = Loading }

        StreamUpdated (EventStream.Received (Event.AuditRunFinished _ Audit.Completed)) ->
            fetch model

        StreamUpdated (EventStream.Received (Event.ScanFinished _)) ->
            fetch model

        StreamUpdated (EventStream.Received Event.Resync) ->
            fetch model

        StreamUpdated EventStream.Opened ->
            -- A run may have completed while the stream was closed.
            fetch model

        StreamUpdated _ ->
            ( model, Cmd.none )



-- VIEW


{-| The page's title, for the browser's tab.
-}
view : Preferences -> Model -> ( String, Html Msg )
view preferences model =
    case model.audit of
        Loading ->
            ( "Audit", div [] [ backLink, p [ class "mt-6 text-sm text-gray-500" ] [ text "Loading the audit…" ] ] )

        Failed error ->
            ( "Audit"
            , div []
                [ backLink
                , div [ class "mt-6" ]
                    [ if isNotFound error then
                        Ui.Page.header { title = "Audit not found", description = Just "There's no audit at this address.", actions = [] }

                      else
                        Ui.Page.errorBanner ("Couldn't load the audit: " ++ Api.describeError error)
                            [ Button.view Button.Secondary [ onClick ReloadClicked ] "Try again" ]
                    ]
                ]
            )

        Loaded audit ->
            ( audit.name
            , div []
                [ backLink
                , div [ class "mt-6" ]
                    [ Ui.Page.header { title = audit.name, description = Just audit.description, actions = [] } ]
                , div [ class "mt-4 flex items-center gap-x-3 text-sm text-gray-500" ]
                    [ Ui.Audit.severity audit.severity
                    , span [] [ text (Ui.Audit.findingCount preferences (findingCount model audit)) ]
                    ]
                , div [ class "mt-8" ] [ viewFindings preferences model audit ]
                ]
            )


backLink : Html msg
backLink =
    a [ Route.href Route.Audits, class "inline-flex items-center gap-x-1 text-sm font-medium text-gray-500 hover:text-gray-700" ]
        [ Icon.view "size-4" Icon.back, text "Audits" ]


{-| How many files break the audit. The two requests read the database at
different moments, a run may have completed in between, and the findings are
asked for second: once they're here, their total is the latest word.
-}
findingCount : Model -> Audit -> Maybe Int
findingCount model audit =
    case ( audit.findingCount, model.findings ) of
        ( Nothing, Loaded page ) ->
            if page.total == 0 then
                -- Most likely still never run.
                Nothing

            else
                Just page.total

        ( Just _, Loaded page ) ->
            Just page.total

        _ ->
            audit.findingCount


viewFindings : Preferences -> Model -> Audit -> Html Msg
viewFindings preferences model audit =
    case ( findingCount model audit, model.findings ) of
        ( Nothing, _ ) ->
            empty "The audits haven't run yet. Run them from the Audits page to check your files."

        ( _, Loading ) ->
            p [ class "text-sm text-gray-500" ] [ text "Loading the files…" ]

        ( _, Failed error ) ->
            Ui.Page.errorBanner ("Couldn't load the files: " ++ Api.describeError error)
                [ Button.view Button.Secondary [ onClick ReloadClicked ] "Try again" ]

        ( _, Loaded page ) ->
            if page.total == 0 then
                empty "No files break this audit."

            else if List.isEmpty page.results then
                -- Past the end: the list shrank, or the URL was typed.
                div []
                    [ empty "There are no files on this page."
                    , pagination preferences model.slug page
                    ]

            else
                div []
                    [ ul
                        [ attribute "role" "list"
                        , class "divide-y divide-gray-100 rounded-lg bg-white px-6 shadow-xs ring-1 ring-gray-900/5"
                        ]
                        (List.map viewFinding page.results)
                    , pagination preferences model.slug page
                    ]


empty : String -> Html msg
empty message =
    p [ class "rounded-lg border-2 border-dashed border-gray-300 p-12 text-center text-sm text-gray-500" ]
        [ text message ]


viewFinding : Finding -> Html msg
viewFinding finding =
    li [ class "py-4" ]
        [ div [ class "flex items-center justify-between gap-x-6" ]
            [ p [ class "min-w-0 truncate text-sm/6 font-semibold text-gray-900" ] [ text finding.fileName ]
            , p [ class "flex-none text-xs text-gray-500" ] [ text finding.libraryName ]
            ]
        , p [ class "mt-1 truncate font-mono text-xs/5 text-gray-500" ] [ text finding.path ]
        ]


{-| "Showing 51–100 of 123", with links to the pages either side.
-}
pagination : Preferences -> String -> Api.Page a -> Html msg
pagination preferences slug page =
    let
        first =
            (page.page - 1) * page.pageSize + 1

        last =
            min page.total (page.page * page.pageSize)

        hasNext =
            page.page * page.pageSize < page.total

        link toPage =
            a
                [ Route.href (Route.Audit { slug = slug, page = toPage })
                , class "inline-flex items-center gap-x-1 rounded-md bg-white px-3 py-2 text-sm font-semibold text-gray-900 shadow-xs ring-1 ring-gray-300 ring-inset hover:bg-gray-50"
                ]
    in
    nav [ attribute "aria-label" "Pages", class "mt-4 flex items-center justify-between" ]
        [ p [ class "text-sm text-gray-700" ]
            [ text
                (if first > last then
                    Ui.Audit.findingCount preferences (Just page.total) ++ " in all"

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


isNotFound : Api.Error -> Bool
isNotFound error =
    case error of
        Api.Rejected { code } ->
            code == "audit_not_found"

        _ ->
            False
