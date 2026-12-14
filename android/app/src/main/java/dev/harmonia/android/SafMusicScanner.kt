package dev.harmonia.android

import android.content.Context
import android.media.MediaMetadataRetriever
import android.net.Uri
import android.provider.DocumentsContract
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.security.MessageDigest
import java.util.ArrayDeque
import java.util.concurrent.Executors

/**
 * Background Storage Access Framework (SAF) music folder scanner for Harmonia Lite.
 * Traverses user-granted document trees strictly via `ContentResolver` + `DocumentsContract`
 * without assuming filesystem paths or modifying user files.
 */
object SafMusicScanner {
    const val PREFS_NAME = "harmonia_lite_prefs"
    const val KEY_TREE_URI = "saf_tree_uri"
    const val KEY_FOLDER_NAME = "saf_folder_name"

    private const val MAX_ARTWORK_BYTES = 10L * 1024L * 1024L
    private val AUDIO_EXTENSIONS = setOf(
        "mp3", "flac", "m4a", "aac", "ogg", "opus", "wav", "wma", "alac", "aiff", "aif", "wv", "mpc"
    )
    private val COVER_FILENAMES = setOf(
        "cover.jpg", "cover.jpeg", "cover.png",
        "folder.jpg", "folder.jpeg", "folder.png",
        "front.jpg", "front.jpeg", "front.png"
    )

    private val scanExecutor = Executors.newSingleThreadExecutor()

    fun scanAsync(context: Context, treeUri: Uri, savedFolderName: String? = null) {
        val appCtx = context.applicationContext ?: context
        scanExecutor.execute {
            scanBlocking(appCtx, treeUri, savedFolderName)
        }
    }

    internal fun scanBlocking(context: Context, treeUri: Uri, savedFolderName: String? = null) {
        val resolver = context.contentResolver
        val rootDocId = try {
            DocumentsContract.getTreeDocumentId(treeUri)
        } catch (t: Throwable) {
            notifyError("Invalid folder URI: ${t.message ?: "unknown error"}")
            return
        }

        val folderName = resolveFolderName(context, treeUri, rootDocId, savedFolderName)
        val artCacheDir = File(context.cacheDir, "lite_art").apply {
            if (!exists()) mkdirs()
        }

        val tracks = JSONArray()
        val queue = ArrayDeque<String>()
        queue.add(rootDocId)

        val projection = arrayOf(
            DocumentsContract.Document.COLUMN_DOCUMENT_ID,
            DocumentsContract.Document.COLUMN_DISPLAY_NAME,
            DocumentsContract.Document.COLUMN_MIME_TYPE,
            DocumentsContract.Document.COLUMN_SIZE
        )

        try {
            // Probe root readability first so missing/revoked trees fail cleanly.
            val rootUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, rootDocId)
            resolver.query(rootUri, arrayOf(DocumentsContract.Document.COLUMN_DOCUMENT_ID), null, null, null)
                ?.use { cursor ->
                    if (!cursor.moveToFirst()) {
                        notifyError("Selected folder is no longer accessible")
                        return
                    }
                } ?: run {
                notifyError("Selected folder could not be opened")
                return
            }

            while (queue.isNotEmpty()) {
                val parentDocId = queue.removeFirst()
                val childrenUri = DocumentsContract.buildChildDocumentsUriUsingTree(treeUri, parentDocId)

                data class AudioEntry(
                    val docId: String,
                    val displayName: String,
                    val mimeType: String,
                    val size: Long
                )

                val audioEntries = mutableListOf<AudioEntry>()
                var folderCoverDocId: String? = null

                resolver.query(childrenUri, projection, null, null, null)?.use { cursor ->
                    val idCol = cursor.getColumnIndex(DocumentsContract.Document.COLUMN_DOCUMENT_ID)
                    val nameCol = cursor.getColumnIndex(DocumentsContract.Document.COLUMN_DISPLAY_NAME)
                    val mimeCol = cursor.getColumnIndex(DocumentsContract.Document.COLUMN_MIME_TYPE)
                    val sizeCol = cursor.getColumnIndex(DocumentsContract.Document.COLUMN_SIZE)

                    while (cursor.moveToNext()) {
                        val docId = if (idCol >= 0) cursor.getString(idCol) else null
                        val displayName = if (nameCol >= 0) cursor.getString(nameCol) else null
                        if (docId.isNullOrEmpty() || displayName.isNullOrEmpty()) continue
                        if (displayName.startsWith(".")) continue

                        val mimeType = (if (mimeCol >= 0) cursor.getString(mimeCol) else null) ?: ""
                        val size = if (sizeCol >= 0 && !cursor.isNull(sizeCol)) cursor.getLong(sizeCol) else 0L

                        if (mimeType == DocumentsContract.Document.MIME_TYPE_DIR) {
                            queue.add(docId)
                        } else if (isFolderCoverImage(displayName, mimeType)) {
                            if (folderCoverDocId == null) {
                                folderCoverDocId = docId
                            }
                        } else if (isAudioDocument(displayName, mimeType)) {
                            audioEntries.add(AudioEntry(docId, displayName, mimeType, size))
                        }
                    }
                }

                var cachedFolderCoverPath: String? = null

                for (entry in audioEntries) {
                    val docUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, entry.docId)
                    var title = stripFileExtension(entry.displayName)
                    var artist = ""
                    var album = ""
                    var albumArtist = ""
                    var genre = ""
                    var year = 0
                    var trackNumber = 0
                    var discNumber = 0
                    var durationMs = 0L
                    var artworkPath = ""

                    val retriever = MediaMetadataRetriever()
                    try {
                        retriever.setDataSource(context, docUri)
                        retriever.extractMetadata(MediaMetadataRetriever.METADATA_KEY_TITLE)
                            ?.trim()
                            ?.takeIf { it.isNotEmpty() }
                            ?.let { title = it }
                        artist = retriever.extractMetadata(MediaMetadataRetriever.METADATA_KEY_ARTIST)
                            ?.trim() ?: ""
                        album = retriever.extractMetadata(MediaMetadataRetriever.METADATA_KEY_ALBUM)
                            ?.trim() ?: ""
                        albumArtist = retriever.extractMetadata(MediaMetadataRetriever.METADATA_KEY_ALBUMARTIST)
                            ?.trim() ?: ""
                        genre = retriever.extractMetadata(MediaMetadataRetriever.METADATA_KEY_GENRE)
                            ?.trim() ?: ""
                        val rawYear = retriever.extractMetadata(MediaMetadataRetriever.METADATA_KEY_YEAR)
                            ?: retriever.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DATE)
                        year = parseYear(rawYear)
                        trackNumber = parseTrackOrDiscNumber(
                            retriever.extractMetadata(MediaMetadataRetriever.METADATA_KEY_CD_TRACK_NUMBER)
                        )
                        discNumber = parseTrackOrDiscNumber(
                            retriever.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DISC_NUMBER)
                        )
                        durationMs = retriever.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION)
                            ?.toLongOrNull()
                            ?.coerceAtLeast(0L) ?: 0L

                        val embedded = retriever.embeddedPicture
                        if (embedded != null && embedded.isNotEmpty()) {
                            val artKey = if (album.isNotEmpty()) {
                                "emb:$album:${albumArtist.ifEmpty { artist }}"
                            } else {
                                "emb:${entry.docId}"
                            }
                            artworkPath = cacheEmbeddedArt(artCacheDir, artKey, embedded) ?: ""
                        }
                    } catch (_: Throwable) {
                        // Fall back to filename-based metadata when retriever fails on a single file.
                    } finally {
                        try {
                            retriever.release()
                        } catch (_: Throwable) {
                        }
                    }

                    if (artworkPath.isEmpty() && folderCoverDocId != null) {
                        if (cachedFolderCoverPath == null) {
                            cachedFolderCoverPath = cacheFolderCover(
                                context,
                                treeUri,
                                parentDocId,
                                folderCoverDocId!!,
                                artCacheDir
                            ) ?: ""
                        }
                        artworkPath = cachedFolderCoverPath ?: ""
                    }

                    val obj = JSONObject().apply {
                        put("uri", docUri.toString())
                        put("title", title)
                        put("artist", artist)
                        put("album", album)
                        put("albumArtist", albumArtist)
                        put("genre", genre)
                        put("year", year)
                        put("trackNumber", trackNumber)
                        put("discNumber", discNumber)
                        put("durationMs", durationMs)
                        put("size", entry.size)
                        put("mimeType", entry.mimeType)
                        put("artworkPath", artworkPath)
                    }
                    tracks.put(obj)
                }
            }

            notifyComplete(treeUri.toString(), folderName, tracks.toString())
        } catch (_: SecurityException) {
            notifyError("Folder permission was revoked; please re-select your music folder")
        } catch (t: Throwable) {
            notifyError(t.message ?: "Failed to scan music folder")
        }
    }

    internal fun resolveFolderName(
        context: Context,
        treeUri: Uri,
        rootDocId: String,
        savedFolderName: String?
    ): String {
        if (!savedFolderName.isNullOrBlank()) {
            return savedFolderName.trim()
        }
        try {
            val rootUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, rootDocId)
            context.contentResolver.query(
                rootUri,
                arrayOf(DocumentsContract.Document.COLUMN_DISPLAY_NAME),
                null,
                null,
                null
            )?.use { cursor ->
                if (cursor.moveToFirst()) {
                    val name = cursor.getString(0)
                    if (!name.isNullOrBlank()) return name.trim()
                }
            }
        } catch (_: Throwable) {
        }
        return treeUri.lastPathSegment?.substringAfterLast(':')?.ifBlank { "Music" } ?: "Music"
    }

    private fun cacheEmbeddedArt(cacheDir: File, key: String, bytes: ByteArray): String? {
        if (bytes.isEmpty() || bytes.size.toLong() > MAX_ARTWORK_BYTES) return null
        val dest = File(cacheDir, "${computeSha256Hex(key)}.img")
        if (dest.isFile && dest.length() > 0L) {
            return dest.absolutePath
        }
        return try {
            val tmp = File(cacheDir, "${dest.name}.tmp")
            FileOutputStream(tmp).use { out ->
                out.write(bytes)
                out.fd.sync()
            }
            if (!tmp.renameTo(dest)) {
                tmp.copyTo(dest, overwrite = true)
                tmp.delete()
            }
            dest.absolutePath
        } catch (_: Throwable) {
            null
        }
    }

    private fun cacheFolderCover(
        context: Context,
        treeUri: Uri,
        parentDocId: String,
        coverDocId: String,
        cacheDir: File
    ): String? {
        val dest = File(cacheDir, "${computeSha256Hex("dir:$parentDocId:$coverDocId")}.img")
        if (dest.isFile && dest.length() > 0L) {
            return dest.absolutePath
        }
        return try {
            val coverUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, coverDocId)
            context.contentResolver.openInputStream(coverUri)?.use { input ->
                when (HarmoniaBridge.copyImageStreamWithLimit(input, dest, MAX_ARTWORK_BYTES)) {
                    is ImageCopyOutcome.Success -> dest.absolutePath
                    else -> null
                }
            }
        } catch (_: Throwable) {
            null
        }
    }

    private fun notifyComplete(treeUri: String, folderName: String, tracksJson: String) {
        try {
            HarmoniaBridge.ensureLoaded()
            HarmoniaBridge.nativeOnSafScanComplete(treeUri, folderName, tracksJson)
        } catch (_: UnsatisfiedLinkError) {
        }
    }

    private fun notifyError(message: String) {
        try {
            HarmoniaBridge.ensureLoaded()
            HarmoniaBridge.nativeOnSafScanError(message)
        } catch (_: UnsatisfiedLinkError) {
        }
    }

    internal fun parseTrackOrDiscNumber(raw: String?): Int {
        if (raw.isNullOrBlank()) return 0
        val head = raw.trim().substringBefore('/').trim()
        return head.toIntOrNull()?.coerceAtLeast(0) ?: 0
    }

    internal fun parseYear(raw: String?): Int {
        if (raw.isNullOrBlank()) return 0
        val match = Regex("""(\d{4})""").find(raw) ?: return 0
        return match.groupValues[1].toIntOrNull() ?: 0
    }

    internal fun stripFileExtension(name: String): String {
        val dot = name.lastIndexOf('.')
        return if (dot > 0) name.substring(0, dot) else name
    }

    internal fun isAudioDocument(displayName: String, mimeType: String?): Boolean {
        val mime = mimeType?.trim()?.lowercase() ?: ""
        if (mime == DocumentsContract.Document.MIME_TYPE_DIR) return false
        if (mime.startsWith("audio/")) return true
        if (mime.isEmpty() || mime == "application/octet-stream" || mime == "application/ogg") {
            val ext = displayName.substringAfterLast('.', "").lowercase()
            return ext in AUDIO_EXTENSIONS
        }
        return false
    }

    internal fun isFolderCoverImage(displayName: String, mimeType: String?): Boolean {
        if (mimeType == DocumentsContract.Document.MIME_TYPE_DIR) return false
        return displayName.trim().lowercase() in COVER_FILENAMES
    }

    internal fun computeSha256Hex(input: String): String {
        val digest = MessageDigest.getInstance("SHA-256").digest(input.toByteArray(Charsets.UTF_8))
        return digest.joinToString("") { "%02x".format(it) }
    }
}
