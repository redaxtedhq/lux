port module EventStream exposing (Message(..), listen)

{-| The server's event stream (`GET /api/events`), which `main.js` keeps open
and reopens when it drops.

A page that shows something a job changes listens, and fetches what it shows
again when the stream opens: whatever happened while it was closed was missed.
An event that can't be read is taken as a `Resync`, for the same reason.

@docs Message, listen

-}

import Api.Event as Event exposing (Event)
import Json.Decode as Decode


type Message
    = Received Event
      -- The stream is open: from now on, nothing is missed.
    | Opened
      -- The server can't be reached. The stream is reopened once it can.
    | Lost


listen : (Message -> msg) -> Sub msg
listen toMsg =
    Sub.batch
        [ serverEvent (decode >> Received >> toMsg)
        , eventStreamChanged
            (\isOpen ->
                toMsg
                    (if isOpen then
                        Opened

                     else
                        Lost
                    )
            )
        ]


decode : String -> Event
decode data =
    Decode.decodeString Event.decoder data
        |> Result.withDefault Event.Resync


{-| Each event's JSON, as the server sent it.
-}
port serverEvent : (String -> msg) -> Sub msg


{-| Whether the stream is open.
-}
port eventStreamChanged : (Bool -> msg) -> Sub msg
