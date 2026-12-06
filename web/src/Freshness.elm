module Freshness exposing (Job, isNewer)

{-| Telling news of a job (a scan, or a run of the audits) from news that's
already out of date.

News arrives from responses and from the event stream, and a response can
arrive late, after newer news. A page keeps the latest it knows of, and takes
in only what's newer.

@docs Job, isNewer

-}

import Time


{-| What's needed of a job to order news of it.
-}
type alias Job id =
    { id : id
    , startedAt : Time.Posix
    , isRunning : Bool
    }


{-| Whether `news` is newer than what's `known`. One job runs at a time, so a
job that started later is newer. News of the same job is newer only while it's
known to be running: a finished job doesn't change, so a late answer can't take
it back to running. (Two answers about the same running job aren't ordered:
the counts in an older one are replaced by the next.)
-}
isNewer : Maybe (Job id) -> Job id -> Bool
isNewer known news =
    case known of
        Nothing ->
            True

        Just current ->
            if current.id == news.id then
                current.isRunning

            else
                Time.posixToMillis news.startedAt > Time.posixToMillis current.startedAt
