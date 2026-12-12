package com.github.remux.nsh;

import android.app.DownloadManager;
import android.content.Context;
import android.database.Cursor;
import android.net.Uri;
import android.util.Log;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;

/**
 * The files of downloaded films and episodes, fetched by Android's own DownloadManager: it goes on
 * while the app is closed, takes up again after the line broke off, waits for Wi-Fi where asked to,
 * and shows its notification. Why Java: the DownloadManager is Android's, and the app has no other
 * way to it. The files go to the app's own folder on the device's storage (no permission needed;
 * they go with the app). What is downloaded, and what it is, the app keeps itself
 * (`src/downloads`); this only fetches, and says how far each one is.
 */
public final class Downloads {
    private static final String TAG = "Remux";
    private static Context app;

    private Downloads() {}

    /** Once, with the app's context. */
    public static void init(Context context) {
        app = context.getApplicationContext();
    }

    private static DownloadManager manager() {
        return (DownloadManager) app.getSystemService(Context.DOWNLOAD_SERVICE);
    }

    /** The folder the downloads go to, or "" where the device has none. */
    public static String dir() {
        File dir = app.getExternalFilesDir("downloads");
        if (dir == null) return "";
        dir.mkdirs();
        return dir.getAbsolutePath();
    }

    /** Starts fetching `url` into the file `path`: the DownloadManager's id of it, or -1. */
    public static long enqueue(String url, String path, String title, String description, boolean wifiOnly) {
        try {
            File file = new File(path);
            File parent = file.getParentFile();
            if (parent != null) parent.mkdirs();
            DownloadManager.Request request = new DownloadManager.Request(Uri.parse(url))
                    .setDestinationUri(Uri.fromFile(file))
                    .setTitle(title)
                    .setDescription(description)
                    .setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED)
                    .setAllowedOverMetered(!wifiOnly)
                    .setAllowedOverRoaming(!wifiOnly);
            return manager().enqueue(request);
        } catch (Exception e) {
            Log.w(TAG, "download: " + e);
            return -1;
        }
    }

    /** Stops a download and deletes what it fetched. */
    public static void remove(long id) {
        try {
            manager().remove(id);
        } catch (Exception e) {
            Log.w(TAG, "download remove: " + e);
        }
    }

    /**
     * How far the app's downloads are, as JSON: [{id, state, bytes, total, reason}], the state one
     * of "queued", "waiting" (for Wi-Fi, for the line), "running", "done", "failed".
     */
    public static String snapshot() {
        JSONArray list = new JSONArray();
        try (Cursor cursor = manager().query(new DownloadManager.Query())) {
            if (cursor == null) return "[]";
            int idAt = cursor.getColumnIndex(DownloadManager.COLUMN_ID);
            int statusAt = cursor.getColumnIndex(DownloadManager.COLUMN_STATUS);
            int bytesAt = cursor.getColumnIndex(DownloadManager.COLUMN_BYTES_DOWNLOADED_SO_FAR);
            int totalAt = cursor.getColumnIndex(DownloadManager.COLUMN_TOTAL_SIZE_BYTES);
            int reasonAt = cursor.getColumnIndex(DownloadManager.COLUMN_REASON);
            while (cursor.moveToNext()) {
                int status = cursor.getInt(statusAt);
                int reason = cursor.getInt(reasonAt);
                String state;
                String why = "";
                switch (status) {
                    case DownloadManager.STATUS_PENDING: state = "queued"; break;
                    case DownloadManager.STATUS_RUNNING: state = "running"; break;
                    case DownloadManager.STATUS_SUCCESSFUL: state = "done"; break;
                    case DownloadManager.STATUS_PAUSED:
                        state = "waiting";
                        why = paused(reason);
                        break;
                    default:
                        state = "failed";
                        why = failed(reason);
                }
                JSONObject item = new JSONObject();
                item.put("id", cursor.getLong(idAt));
                item.put("state", state);
                item.put("bytes", cursor.getLong(bytesAt));
                item.put("total", cursor.getLong(totalAt));
                item.put("reason", why);
                list.put(item);
            }
        } catch (Exception e) {
            Log.w(TAG, "download snapshot: " + e);
        }
        return list.toString();
    }

    private static String paused(int reason) {
        switch (reason) {
            case DownloadManager.PAUSED_QUEUED_FOR_WIFI: return "Waiting for Wi-Fi";
            case DownloadManager.PAUSED_WAITING_FOR_NETWORK: return "Waiting for a connection";
            case DownloadManager.PAUSED_WAITING_TO_RETRY: return "Trying again soon";
            default: return "Paused";
        }
    }

    private static String failed(int reason) {
        switch (reason) {
            case DownloadManager.ERROR_INSUFFICIENT_SPACE: return "Not enough space on the device";
            case DownloadManager.ERROR_DEVICE_NOT_FOUND: return "The storage is not there";
            case DownloadManager.ERROR_CANNOT_RESUME: return "Could not take it up again";
            case DownloadManager.ERROR_HTTP_DATA_ERROR: return "The connection broke off";
            case DownloadManager.ERROR_TOO_MANY_REDIRECTS: return "The server sent it on too often";
            case DownloadManager.ERROR_FILE_ERROR: return "Could not write the file";
            default:
                return reason >= 400 && reason < 600 ? "The server answered " + reason : "It failed";
        }
    }
}
