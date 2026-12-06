module Page.Libraries exposing (Dialog, Model, Msg, ScanRequest, init, subscriptions, update, view)

{-| Lists the libraries; adds, edits and removes them; and scans them.

Validation is the server's: the form sends what was typed and shows the
server's message under each field it rejects. After a change the list is
fetched again, so it always shows what the server saved (normalized names and
paths included).

A scan runs on the server, one at a time. The page follows the running one
over the event stream, which sends its progress every second, and fetches the
list again as each library's part of it finishes, for the new scan times.

-}

import Api
import Api.Event as Event
import Api.Library as Library exposing (Library)
import Api.Preferences exposing (Preferences)
import Api.Scan as Scan exposing (Scan)
import Dict exposing (Dict)
import EventStream
import Format
import Freshness
import Html exposing (Html, div, h2, li, p, span, text, ul)
import Html.Attributes exposing (attribute, autofocus, class, disabled, id, novalidate, type_)
import Html.Events exposing (onClick, onSubmit)
import Process
import Remote exposing (Remote(..))
import Task
import Time
import Ui.Badge as Badge
import Ui.Button as Button
import Ui.Dialog as Dialog
import Ui.Field as Field
import Ui.Icon as Icon
import Ui.Page
import Ui.Scan



-- MODEL


type alias Model =
    { libraries : Remote (List Library)

    -- Counts the requests for the list. A response is taken only if it
    -- answers the latest, so an older one can't undo a newer one.
    , listRequest : Int
    , dialog : Maybe Dialog

    -- Counts the dialogs opened. A dialog's requests carry its number, so a
    -- late response can't land in a dialog opened after it.
    , dialogNumber : Int

    -- The latest scan the page knows of: the running one, or the last to
    -- finish. Shown unless it has been dismissed.
    , scan : Maybe Scan
    , dismissed : Maybe Scan.Id

    -- The latest scan the event stream said has finished, whether or not
    -- it's known how: news that it runs is out of date.
    , ended : Maybe Scan.Id
    , scanRequest : ScanRequest

    -- Counts the times the page has caught up with the server (see
    -- `catchUp`). Answers about scans asked for before the latest are
    -- ignored.
    , epoch : Int
    , isRetryScheduled : Bool

    -- What went wrong with the last request about scans, if anything. Cleared
    -- by the next news of the scan.
    , scanProblem : Maybe String
    }


{-| A request to start or cancel a scan, on its way.
-}
type ScanRequest
    = NoScanRequest
    | Starting
    | Cancelling


type Dialog
    = FormDialog Form
    | RemoveDialog Removal


type alias Form =
    { -- `Nothing` when adding one.
      editing : Maybe Library
    , fields : Library.Fields
    , errors : Dict String String
    , status : Status
    }


type alias Removal =
    { library : Library
    , status : Status
    }


{-| Where a dialog's request is. `Refused` holds a message that isn't about
one field.
-}
type Status
    = Ready
    | Sending
    | Refused String


init : ( Model, Cmd Msg )
init =
    let
        ( model, listCmd ) =
            fetchList
                { libraries = Loading
                , listRequest = 0
                , dialog = Nothing
                , dialogNumber = 0
                , scan = Nothing
                , dismissed = Nothing
                , ended = Nothing
                , scanRequest = NoScanRequest
                , epoch = 0
                , isRetryScheduled = False
                , scanProblem = Nothing
                }
    in
    ( model, Cmd.batch [ listCmd, Scan.active (GotActiveScan 0) ] )


{-| Asks for the list, superseding any request still on its way.
-}
fetchList : Model -> ( Model, Cmd Msg )
fetchList model =
    let
        number =
            model.listRequest + 1
    in
    ( { model | listRequest = number }, Library.list (GotLibraries number) )


{-| The event stream, which says when what the page shows has changed.
-}
subscriptions : Sub Msg
subscriptions =
    EventStream.listen StreamUpdated



-- UPDATE


type Msg
    = GotLibraries Int (Result Api.Error (List Library))
    | ReloadClicked
    | AddClicked
    | EditClicked Library
    | RemoveClicked Library
    | DialogClosed
    | NameChanged String
    | PathChanged String
    | EnabledToggled
    | FormSubmitted
    | GotSaved Int (Result Api.Error Library)
    | RemoveConfirmed
    | GotRemoved Int (Result Api.Error ())
      -- Answers about scans carry the epoch they were asked in (see `catchUp`).
    | GotActiveScan Int (Result Api.Error (Maybe Scan))
    | ScanAllClicked
    | ScanClicked Library
    | GotStarted Int (Result Api.Error Scan)
    | StreamUpdated EventStream.Message
    | GotScan Int Scan.Id (Result Api.Error Scan)
    | RetryTicked
    | CancelScanClicked
    | GotCancelled Int (Result Api.Error Scan)
    | DismissScanClicked


update : Msg -> Model -> ( Model, Cmd Msg )
update msg model =
    case msg of
        GotLibraries number result ->
            if number == model.listRequest then
                ( { model | libraries = Remote.fromResult result }, Cmd.none )

            else
                ( model, Cmd.none )

        ReloadClicked ->
            fetchList { model | libraries = Loading }

        AddClicked ->
            ( openDialog (FormDialog (newForm Nothing { name = "", path = "", isEnabled = True })) model
            , Cmd.none
            )

        EditClicked library ->
            ( openDialog
                (FormDialog
                    (newForm (Just library)
                        { name = library.name, path = library.path, isEnabled = library.isEnabled }
                    )
                )
                model
            , Cmd.none
            )

        RemoveClicked library ->
            ( openDialog (RemoveDialog { library = library, status = Ready }) model, Cmd.none )

        DialogClosed ->
            ( { model | dialog = Nothing }, Cmd.none )

        NameChanged name ->
            ( updateForm (\form -> { form | fields = setName name form.fields, errors = Dict.remove "name" form.errors }) model
            , Cmd.none
            )

        PathChanged path ->
            ( updateForm (\form -> { form | fields = setPath path form.fields, errors = Dict.remove "path" form.errors }) model
            , Cmd.none
            )

        EnabledToggled ->
            ( updateForm (\form -> { form | fields = toggleEnabled form.fields }) model, Cmd.none )

        FormSubmitted ->
            case model.dialog of
                Just (FormDialog form) ->
                    if form.status == Sending then
                        ( model, Cmd.none )

                    else
                        ( { model | dialog = Just (FormDialog { form | status = Sending }) }
                        , case form.editing of
                            Nothing ->
                                Library.create form.fields (GotSaved model.dialogNumber)

                            Just library ->
                                Library.update library.id form.fields (GotSaved model.dialogNumber)
                        )

                _ ->
                    ( model, Cmd.none )

        GotSaved number (Ok _) ->
            fetchList (ifStillOpen number closeForm model)

        GotSaved number (Err error) ->
            ( ifStillOpen number (updateForm (refuseForm error)) model, Cmd.none )

        RemoveConfirmed ->
            case model.dialog of
                Just (RemoveDialog removal) ->
                    if removal.status == Sending then
                        ( model, Cmd.none )

                    else
                        ( { model | dialog = Just (RemoveDialog { removal | status = Sending }) }
                        , Library.delete removal.library.id (GotRemoved model.dialogNumber)
                        )

                _ ->
                    ( model, Cmd.none )

        GotRemoved number (Ok ()) ->
            fetchList (ifStillOpen number closeRemoval model)

        GotRemoved number (Err error) ->
            if isNotFound error then
                -- Already gone, which is what was asked for.
                fetchList (ifStillOpen number closeRemoval model)

            else
                ( ifStillOpen number (refuseRemoval error) model, Cmd.none )

        GotActiveScan epoch result ->
            if epoch /= model.epoch then
                -- From before the stream reopened: the catch-up asked again.
                ( model, Cmd.none )

            else
                case result of
                    Ok (Just scan) ->
                        followed scan model

                    Ok Nothing ->
                        case model.scan of
                            Just scan ->
                                if Scan.isRunning scan then
                                    -- It ended unseen: find out how.
                                    ( model, getScan scan.id model )

                                else
                                    ( model, Cmd.none )

                            Nothing ->
                                ( model, Cmd.none )

                    Err error ->
                        retryLater
                            { model | scanProblem = Just ("Couldn't check for a running scan: " ++ Api.describeError error) }

        ScanAllClicked ->
            startScan Nothing model

        ScanClicked library ->
            startScan (Just library.id) model

        GotStarted epoch (Ok scan) ->
            let
                started =
                    { model | scanRequest = NoScanRequest }
            in
            if epoch == model.epoch then
                -- Through `followed`, since the event stream may have brought
                -- newer news of it already (an empty library can finish first).
                followed scan started

            else
                -- Asked before the stream reopened, so it may be out of date;
                -- the catch-up didn't ask about it if it has finished since.
                ( started, getScan scan.id started )

        GotStarted _ (Err error) ->
            let
                refused =
                    { model
                        | scanRequest = NoScanRequest
                        , scanProblem = Just ("Couldn't start the scan: " ++ Api.describeError error)
                    }
            in
            case problemCode error of
                Just "scan_running" ->
                    -- Started elsewhere: follow that one.
                    catchUp refused

                Just "library_not_found" ->
                    fetchList refused

                _ ->
                    ( refused, Cmd.none )

        StreamUpdated (EventStream.Received event) ->
            case event of
                Event.ScanStarted id ->
                    ( model, getScan id model )

                Event.ScanProgress scan ->
                    followed scan model

                Event.LibraryScanFinished ->
                    fetchList model

                Event.ScanFinished id ->
                    -- Fetched even if it wasn't being followed, to show how
                    -- it ended.
                    ( { model | ended = Just id }, getScan id model )

                Event.Resync ->
                    catchUp model

                _ ->
                    ( model, Cmd.none )

        StreamUpdated EventStream.Opened ->
            catchUp model

        StreamUpdated EventStream.Lost ->
            ( model, Cmd.none )

        GotScan epoch id result ->
            if epoch /= model.epoch then
                ( model, Cmd.none )

            else
                case result of
                    Ok scan ->
                        followed scan model

                    Err error ->
                        if problemCode error == Just "scan_not_found" then
                            forget id model

                        else if isKnownFinished id model then
                            ( model, Cmd.none )

                        else
                            retryLater
                                { model | scanProblem = Just ("Couldn't check on the scan: " ++ Api.describeError error) }

        RetryTicked ->
            catchUp { model | isRetryScheduled = False }

        CancelScanClicked ->
            case model.scan of
                Just scan ->
                    if model.scanRequest == NoScanRequest && Scan.isRunning scan then
                        ( { model | scanRequest = Cancelling, scanProblem = Nothing }
                        , Scan.cancel scan.id (GotCancelled model.epoch)
                        )

                    else
                        ( model, Cmd.none )

                Nothing ->
                    ( model, Cmd.none )

        GotCancelled epoch (Ok scan) ->
            let
                done =
                    { model | scanRequest = NoScanRequest }
            in
            if epoch == model.epoch then
                followed scan done

            else
                ( done, getScan scan.id done )

        GotCancelled _ (Err error) ->
            let
                done =
                    { model | scanRequest = NoScanRequest }
            in
            case ( problemCode error, model.scan ) of
                ( Just "scan_finished", Just scan ) ->
                    -- It finished on its own first.
                    ( done, getScan scan.id done )

                ( Just "scan_not_found", Just scan ) ->
                    forget scan.id done

                _ ->
                    ( { done | scanProblem = Just ("Couldn't cancel the scan: " ++ Api.describeError error) }
                    , Cmd.none
                    )

        DismissScanClicked ->
            -- The scan is kept, hidden, so that late news of it is still
            -- recognized as late.
            ( { model | dismissed = Maybe.map .id model.scan, scanProblem = Nothing }, Cmd.none )


startScan : Maybe Library.Id -> Model -> ( Model, Cmd Msg )
startScan libraryId model =
    if isScanning model then
        ( model, Cmd.none )

    else
        ( { model | scanRequest = Starting, scanProblem = Nothing }
        , Scan.start libraryId (GotStarted model.epoch)
        )


getScan : Scan.Id -> Model -> Cmd Msg
getScan id model =
    Scan.get id (GotScan model.epoch id)


{-| Takes in news of a scan, from a response or the event stream, unless
it's older than what the page knows (see `Freshness`). When the scan has just
finished, the list is fetched again for the libraries' new scan times.
-}
followed : Scan -> Model -> ( Model, Cmd Msg )
followed scan model =
    if not (Freshness.isNewer (Maybe.map asJob model.scan) (asJob scan)) then
        ( model, Cmd.none )

    else if Scan.isRunning scan && model.ended == Just scan.id then
        -- Asked before it ended.
        ( model, Cmd.none )

    else if Scan.isRunning scan then
        ( { model | scan = Just scan, scanProblem = Nothing }, Cmd.none )

    else
        fetchList { model | scan = Just scan, scanProblem = Nothing }


asJob : Scan -> Freshness.Job Scan.Id
asJob scan =
    { id = scan.id, startedAt = scan.startedAt, isRunning = Scan.isRunning scan }


{-| Fetches again what may have changed while the event stream was closed:
the list, the scan running now (which tells whether the one followed has
ended), and the last scan heard to have ended if how isn't known yet. Answers
about scans asked for before this are ignored from now on: this asks again,
and they may be older than what it learns.
-}
catchUp : Model -> ( Model, Cmd Msg )
catchUp model =
    let
        epoch =
            model.epoch + 1

        ( fetched, listCmd ) =
            fetchList { model | epoch = epoch }
    in
    ( fetched
    , Cmd.batch
        [ listCmd
        , Scan.active (GotActiveScan epoch)
        , case model.ended of
            Just id ->
                if isKnownFinished id model then
                    Cmd.none

                else
                    getScan id fetched

            Nothing ->
                Cmd.none
        ]
    )


{-| Catches up again in a few seconds, after a request about the scan failed.
Without it, a scan whose end was heard but couldn't be fetched would show as
running until the stream reopened.
-}
retryLater : Model -> ( Model, Cmd Msg )
retryLater model =
    if model.isRetryScheduled then
        ( model, Cmd.none )

    else
        ( { model | isRetryScheduled = True }
        , Process.sleep 5000 |> Task.perform (\_ -> RetryTicked)
        )


{-| Stops following scan `id`, which is gone: its library was removed,
taking it along. The list changed too, and another scan may be running.
-}
forget : Scan.Id -> Model -> ( Model, Cmd Msg )
forget id model =
    if Maybe.map .id model.scan == Just id then
        catchUp { model | scan = Nothing, scanProblem = Nothing }

    else
        ( model, Cmd.none )


{-| How scan `id` ended is known: news of it can't change what's shown.
-}
isKnownFinished : Scan.Id -> Model -> Bool
isKnownFinished id model =
    case model.scan of
        Just scan ->
            scan.id == id && not (Scan.isRunning scan)

        Nothing ->
            False


{-| A scan is running, or about to.
-}
isScanning : Model -> Bool
isScanning model =
    model.scanRequest == Starting || Maybe.withDefault False (Maybe.map Scan.isRunning model.scan)


problemCode : Api.Error -> Maybe String
problemCode error =
    case error of
        Api.Rejected problem ->
            Just problem.code

        _ ->
            Nothing


openDialog : Dialog -> Model -> Model
openDialog dialog model =
    { model | dialog = Just dialog, dialogNumber = model.dialogNumber + 1 }


{-| Applies a response to the dialog that sent it, if that dialog is still the
open one. The user may have closed it, and opened another, while it waited.
-}
ifStillOpen : Int -> (Model -> Model) -> Model -> Model
ifStillOpen number change model =
    if number == model.dialogNumber then
        change model

    else
        model


newForm : Maybe Library -> Library.Fields -> Form
newForm editing fields =
    { editing = editing, fields = fields, errors = Dict.empty, status = Ready }


setName : String -> Library.Fields -> Library.Fields
setName name fields =
    { fields | name = name }


setPath : String -> Library.Fields -> Library.Fields
setPath path fields =
    { fields | path = path }


toggleEnabled : Library.Fields -> Library.Fields
toggleEnabled fields =
    { fields | isEnabled = not fields.isEnabled }


{-| Only touches the form if it's open.
-}
updateForm : (Form -> Form) -> Model -> Model
updateForm change model =
    case model.dialog of
        Just (FormDialog form) ->
            { model | dialog = Just (FormDialog (change form)) }

        _ ->
            model


closeForm : Model -> Model
closeForm model =
    case model.dialog of
        Just (FormDialog _) ->
            { model | dialog = Nothing }

        _ ->
            model


closeRemoval : Model -> Model
closeRemoval model =
    case model.dialog of
        Just (RemoveDialog _) ->
            { model | dialog = Nothing }

        _ ->
            model


refuseForm : Api.Error -> Form -> Form
refuseForm error form =
    case error of
        Api.Rejected problem ->
            if problem.code == "validation_failed" then
                { form
                    | errors = problem.fields
                    , status =
                        -- The form only has a place for these two.
                        if Dict.isEmpty (Dict.remove "name" (Dict.remove "path" problem.fields)) then
                            Ready

                        else
                            Refused ("Couldn't save the library: " ++ problem.message)
                }

            else
                { form | status = Refused ("Couldn't save the library: " ++ Api.describeError error) }

        _ ->
            { form | status = Refused ("Couldn't save the library: " ++ Api.describeError error) }


refuseRemoval : Api.Error -> Model -> Model
refuseRemoval error model =
    case model.dialog of
        Just (RemoveDialog removal) ->
            { model
                | dialog =
                    Just (RemoveDialog { removal | status = Refused ("Couldn't remove the library: " ++ Api.describeError error) })
            }

        _ ->
            model


isNotFound : Api.Error -> Bool
isNotFound error =
    case error of
        Api.Rejected { code } ->
            code == "library_not_found"

        _ ->
            False



-- VIEW


view : Preferences -> Model -> Html Msg
view preferences model =
    div []
        [ Ui.Page.header
            { title = "Libraries"
            , description = Just "The directories Lūx scans for media files."
            , actions =
                case model.libraries of
                    Loaded (_ :: _) ->
                        [ Button.view Button.Secondary [ onClick ScanAllClicked, disabled (isScanning model) ] "Scan all"
                        , addButton
                        ]

                    _ ->
                        []
            }
        , case model.scanProblem of
            Just problem ->
                div [ class "mt-8" ] [ Ui.Page.errorBanner problem [] ]

            Nothing ->
                text ""
        , case shownScan model of
            Just scan ->
                div [ class "mt-8" ]
                    [ Ui.Scan.panel
                        { onCancel = CancelScanClicked
                        , onDismiss = DismissScanClicked
                        , isCancelling = model.scanRequest == Cancelling
                        , preferences = preferences
                        }
                        scan
                    ]

            Nothing ->
                text ""
        , div [ class "mt-8" ] [ viewLibraries preferences model ]
        , case model.dialog of
            Just (FormDialog form) ->
                viewForm form

            Just (RemoveDialog removal) ->
                viewRemoval removal

            Nothing ->
                text ""
        ]


addButton : Html Msg
addButton =
    Button.view Button.Primary [ onClick AddClicked ] "Add library"


viewLibraries : Preferences -> Model -> Html Msg
viewLibraries preferences model =
    case model.libraries of
        Loading ->
            p [ class "text-sm text-gray-500" ] [ text "Loading libraries…" ]

        Failed error ->
            Ui.Page.errorBanner ("Couldn't load the libraries: " ++ Api.describeError error)
                [ Button.view Button.Secondary [ onClick ReloadClicked ] "Try again" ]

        Loaded [] ->
            Html.button
                [ type_ "button"
                , onClick AddClicked
                , class "relative block w-full cursor-pointer rounded-lg border-2 border-dashed border-gray-300 p-12 text-center hover:border-gray-400 focus:outline-2 focus:outline-offset-2 focus:outline-indigo-600"
                ]
                [ Icon.view "mx-auto size-12 text-gray-400" Icon.libraries
                , span [ class "mt-2 block text-sm font-semibold text-gray-900" ] [ text "Add your first library" ]
                , span [ class "mt-1 block text-sm text-gray-500" ] [ text "A library is a directory of media files, such as your movies." ]
                ]

        Loaded libraries ->
            ul
                [ attribute "role" "list"
                , class "divide-y divide-gray-100 rounded-lg bg-white px-6 shadow-xs ring-1 ring-gray-900/5"
                ]
                (List.map (viewLibrary preferences model) libraries)


viewLibrary : Preferences -> Model -> Library -> Html Msg
viewLibrary preferences model library =
    li [ class "flex items-center justify-between gap-x-6 py-5" ]
        [ div [ class "min-w-0" ]
            [ div [ class "flex items-center gap-x-3" ]
                [ p [ class "text-sm/6 font-semibold text-gray-900" ] [ text library.name ]
                , if library.isEnabled then
                    Badge.view Badge.Green "Enabled"

                  else
                    Badge.view Badge.Gray "Disabled"
                , if isBeingScanned model library then
                    Badge.view Badge.Indigo "Scanning"

                  else
                    text ""
                ]
            , div [ class "mt-1 flex items-center gap-x-2 text-xs/5 text-gray-500" ]
                [ p [ class "truncate font-mono" ] [ text library.path ]
                , span [ attribute "aria-hidden" "true" ] [ text "·" ]
                , p [ class "whitespace-nowrap" ] (lastScanned preferences library.lastScannedAt)
                ]
            ]
        , div [ class "flex flex-none items-center gap-x-4" ]
            [ if library.isEnabled then
                Button.view Button.Quiet
                    [ onClick (ScanClicked library)
                    , disabled (isScanning model)
                    , attribute "aria-label" ("Scan " ++ library.name)
                    ]
                    "Scan"

              else
                text ""
            , Button.view Button.Quiet
                [ onClick (EditClicked library), attribute "aria-label" ("Edit " ++ library.name) ]
                "Edit"
            , Button.view Button.QuietDanger
                [ onClick (RemoveClicked library), attribute "aria-label" ("Remove " ++ library.name) ]
                "Remove"
            ]
        ]


{-| The scan to show, unless it has been dismissed.
-}
shownScan : Model -> Maybe Scan
shownScan model =
    case model.scan of
        Just scan ->
            if model.dismissed == Just scan.id then
                Nothing

            else
                Just scan

        Nothing ->
            Nothing


{-| Its part of the scan being followed is running.
-}
isBeingScanned : Model -> Library -> Bool
isBeingScanned model library =
    case model.scan of
        Just scan ->
            List.any (\part -> part.libraryId == library.id && part.status == Scan.LibraryRunning) scan.libraries

        Nothing ->
            False


lastScanned : Preferences -> Maybe Time.Posix -> List (Html msg)
lastScanned preferences scannedAt =
    case scannedAt of
        Just time ->
            [ text "Last scanned "
            , Format.dateTime preferences time
            ]

        Nothing ->
            [ text "Never scanned" ]


viewForm : Form -> Html Msg
viewForm form =
    let
        sending =
            form.status == Sending

        pathHelp =
            case form.editing of
                Just library ->
                    if library.path /= form.fields.path then
                        "Files already found move with the library; the next scan checks them."

                    else
                        pathHelpText

                Nothing ->
                    pathHelpText
    in
    Dialog.view { onClose = DialogClosed, labelledBy = "library-form-title" }
        [ Html.form [ onSubmit FormSubmitted, novalidate True ]
            [ h2 [ id "library-form-title", class "text-base font-semibold text-gray-900" ]
                [ text
                    (case form.editing of
                        Just library ->
                            "Edit " ++ library.name

                        Nothing ->
                            "Add a library"
                    )
                ]
            , p [ class "mt-1 text-sm text-gray-500" ]
                [ text "Scans look for media files anywhere under the library's directory." ]
            , div [ class "mt-6 space-y-6" ]
                [ Field.text
                    { id = "library-name"
                    , label = "Name"
                    , value = form.fields.name
                    , placeholder = "Movies"
                    , help = Nothing
                    , error = Dict.get "name" form.errors
                    , onInput = NameChanged
                    }
                , Field.text
                    { id = "library-path"
                    , label = "Directory"
                    , value = form.fields.path
                    , placeholder = "/media/movies"
                    , help = Just pathHelp
                    , error = Dict.get "path" form.errors
                    , onInput = PathChanged
                    }
                , Field.switch
                    { id = "library-enabled"
                    , label = "Enabled"
                    , description = "Scanning all libraries includes this one. A disabled library keeps its files but isn't scanned."
                    , checked = form.fields.isEnabled
                    , onToggle = EnabledToggled
                    }
                ]
            , viewRefusal form.status
            , div [ class "mt-6 flex justify-end gap-x-3" ]
                [ Button.view Button.Secondary [ onClick DialogClosed ] "Cancel"
                , Button.view Button.Primary
                    [ type_ "submit", disabled sending ]
                    (if sending then
                        "Saving…"

                     else
                        "Save"
                    )
                ]
            ]
        ]


pathHelpText : String
pathHelpText =
    "As the Lūx server sees it: inside its container, if it runs in one."


viewRemoval : Removal -> Html Msg
viewRemoval removal =
    Dialog.view { onClose = DialogClosed, labelledBy = "remove-library-title" }
        [ div [ class "sm:flex sm:items-start" ]
            [ div [ class "mx-auto flex size-12 shrink-0 items-center justify-center rounded-full bg-red-100 sm:mx-0 sm:size-10" ]
                [ Icon.view "size-6 text-red-600" Icon.warning ]
            , div [ class "mt-3 text-center sm:mt-0 sm:ml-4 sm:text-left" ]
                [ h2 [ id "remove-library-title", class "text-base font-semibold text-gray-900" ]
                    [ text ("Remove " ++ removal.library.name ++ "?") ]
                , p [ class "mt-2 text-sm text-gray-500" ]
                    [ text "Lūx forgets the files it found in this library and what it learned about them. The files themselves aren't touched." ]
                ]
            ]
        , viewRefusal removal.status

        -- Cancel comes first, so it's what has focus when the dialog opens.
        , div [ class "mt-5 flex justify-end gap-x-3 sm:mt-4" ]
            [ Button.view Button.Secondary [ onClick DialogClosed, autofocus True ] "Cancel"
            , Button.view Button.Danger
                [ onClick RemoveConfirmed, disabled (removal.status == Sending) ]
                (if removal.status == Sending then
                    "Removing…"

                 else
                    "Remove"
                )
            ]
        ]


viewRefusal : Status -> Html msg
viewRefusal status =
    case status of
        Refused message ->
            div [ class "mt-6" ] [ Ui.Page.errorBanner message [] ]

        _ ->
            text ""
