//! Writing a probe's streams, with the values derived from them.

use sqlx::SqliteConnection;

use crate::ids::MediaFileId;
use crate::probe::{AudioStream, MediaMetadata, SubtitleStream, VideoStream};

/// Inserts every stream of `metadata` for the file. Its earlier streams must
/// already be gone.
pub(super) async fn insert(
    conn: &mut SqliteConnection,
    id: MediaFileId,
    metadata: &MediaMetadata,
) -> Result<(), sqlx::Error> {
    for stream in &metadata.video_streams {
        insert_video(conn, id, stream).await?;
    }
    for stream in &metadata.audio_streams {
        insert_audio(conn, id, stream).await?;
    }
    for stream in &metadata.subtitle_streams {
        insert_subtitle(conn, id, stream).await?;
    }

    Ok(())
}

async fn insert_video(
    conn: &mut SqliteConnection,
    id: MediaFileId,
    stream: &VideoStream,
) -> Result<(), sqlx::Error> {
    let dolby_vision = stream.dolby_vision.as_ref();
    let disposition = &stream.disposition;

    sqlx::query(
        "INSERT INTO video_streams (\
             media_file_id, stream_index, codec, profile, width, height, bit_depth, frame_rate, \
             bit_rate_bps, pixel_format, color_primaries, color_space, color_transfer, hdr_format, \
             dolby_vision_profile, dolby_vision_level, dolby_vision_compatibility_id, \
             dolby_vision_has_rpu, dolby_vision_has_enhancement_layer, dolby_vision_has_base_layer, \
             language, title, is_default, is_forced, is_hearing_impaired, is_visual_impaired, \
             is_captions, is_dub, is_original) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(stream.index)
    .bind(&stream.codec)
    .bind(&stream.profile)
    .bind(stream.width)
    .bind(stream.height)
    .bind(stream.bit_depth)
    .bind(stream.frame_rate)
    .bind(stream.bit_rate_bps.and_then(super::int))
    .bind(&stream.pixel_format)
    .bind(&stream.color_primaries)
    .bind(&stream.color_space)
    .bind(&stream.color_transfer)
    .bind(stream.hdr_format().as_str())
    .bind(dolby_vision.map(|dv| dv.profile))
    .bind(dolby_vision.map(|dv| dv.level))
    .bind(dolby_vision.and_then(|dv| dv.compatibility_id))
    .bind(dolby_vision.and_then(|dv| dv.has_rpu))
    .bind(dolby_vision.and_then(|dv| dv.has_enhancement_layer))
    .bind(dolby_vision.and_then(|dv| dv.has_base_layer))
    .bind(&stream.language)
    .bind(&stream.title)
    .bind(disposition.default)
    .bind(disposition.forced)
    .bind(disposition.hearing_impaired)
    .bind(disposition.visual_impaired)
    .bind(disposition.captions)
    .bind(disposition.dub)
    .bind(disposition.original)
    .execute(conn)
    .await?;

    Ok(())
}

async fn insert_audio(
    conn: &mut SqliteConnection,
    id: MediaFileId,
    stream: &AudioStream,
) -> Result<(), sqlx::Error> {
    let disposition = &stream.disposition;

    sqlx::query(
        "INSERT INTO audio_streams (\
             media_file_id, stream_index, codec, profile, format, immersive, is_lossless, \
             channels, channel_layout, layout, sample_rate_hz, bit_rate_bps, language, title, \
             is_default, is_forced, is_hearing_impaired, is_visual_impaired, is_captions, is_dub, \
             is_original) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(stream.index)
    .bind(&stream.codec)
    .bind(&stream.profile)
    .bind(stream.format.as_str())
    .bind(stream.immersive.map(|immersive| immersive.as_str()))
    .bind(stream.is_lossless())
    .bind(stream.channels)
    .bind(&stream.channel_layout)
    .bind(stream.layout().as_str())
    .bind(stream.sample_rate_hz)
    .bind(stream.bit_rate_bps.and_then(super::int))
    .bind(&stream.language)
    .bind(&stream.title)
    .bind(disposition.default)
    .bind(disposition.forced)
    .bind(disposition.hearing_impaired)
    .bind(disposition.visual_impaired)
    .bind(disposition.captions)
    .bind(disposition.dub)
    .bind(disposition.original)
    .execute(conn)
    .await?;

    Ok(())
}

async fn insert_subtitle(
    conn: &mut SqliteConnection,
    id: MediaFileId,
    stream: &SubtitleStream,
) -> Result<(), sqlx::Error> {
    let disposition = &stream.disposition;

    sqlx::query(
        "INSERT INTO subtitle_streams (\
             media_file_id, stream_index, codec, language, title, is_default, is_forced, \
             is_hearing_impaired, is_visual_impaired, is_captions, is_dub, is_original) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(stream.index)
    .bind(&stream.codec)
    .bind(&stream.language)
    .bind(&stream.title)
    .bind(disposition.default)
    .bind(disposition.forced)
    .bind(disposition.hearing_impaired)
    .bind(disposition.visual_impaired)
    .bind(disposition.captions)
    .bind(disposition.dub)
    .bind(disposition.original)
    .execute(conn)
    .await?;

    Ok(())
}
