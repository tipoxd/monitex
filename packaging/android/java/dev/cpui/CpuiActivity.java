package dev.cpui;

import android.app.NativeActivity;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.provider.Settings;
import android.util.Log;
import android.view.ViewGroup;
import android.widget.Toast;

import java.io.File;

/**
 * A {@link NativeActivity} that lets input methods compose text, such as pinyin, into CPUI text
 * inputs.
 *
 * <p>Declare it in the manifest in place of {@code android.app.NativeActivity}.
 */
public class CpuiActivity extends NativeActivity {
    private CpuiInputView input;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        input = new CpuiInputView(this);
        addContentView(input, new ViewGroup.LayoutParams(1, 1));
    }

    /** Starts text input and shows the keyboard, or stops it; called from native code. */
    public void setTextInput(boolean on) {
        runOnUiThread(() -> input.setActive(on));
    }

    /** Restarts text input when focus moves to another text input; called from native code. */
    public void restartTextInput() {
        runOnUiThread(() -> input.restart());
    }

    private static final String TAG = "MonitexUpdate";

    private void toast(String message) {
        runOnUiThread(() -> Toast.makeText(this, message, Toast.LENGTH_LONG).show());
    }

    private void openUnknownSourcesSettings() {
        Intent settings = new Intent(
                Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                Uri.parse("package:" + getPackageName()));
        settings.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        startActivity(settings);
    }

    /** Instala un APK ya descargado en el directorio privado; llamado desde Rust. */
    public boolean installApkFile(String path) {
        File apk = new File(path);
        if (!apk.isFile() || apk.length() == 0) {
            Log.e(TAG, "APK de actualización ausente o vacío: " + path);
            toast("No se encontró el APK descargado");
            return false;
        }
        if (!getPackageManager().canRequestPackageInstalls()) {
            Log.w(TAG, "permiso para instalar apps desconocidas no concedido");
            toast("Permite instalar apps desconocidas para Monitex");
            openUnknownSourcesSettings();
            return false;
        }
        try {
            Uri uri = MonitexFileProvider.uriFor(apk);
            Intent intent = new Intent(Intent.ACTION_VIEW);
            intent.setDataAndType(uri, "application/vnd.android.package-archive");
            intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION
                    | Intent.FLAG_ACTIVITY_NEW_TASK);
            startActivity(intent);
            Log.i(TAG, "instalador abierto para " + apk.length() + " bytes");
            toast("Abriendo instalador…");
            return true;
        } catch (Exception error) {
            Log.e(TAG, "fallo al abrir el instalador", error);
            toast("No se pudo abrir el instalador: " + error.getMessage());
            return false;
        }
    }
}
