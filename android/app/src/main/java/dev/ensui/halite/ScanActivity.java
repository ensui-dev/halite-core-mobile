package dev.ensui.halite;

import android.Manifest;
import android.app.Activity;
import android.content.pm.PackageManager;
import android.graphics.Color;
import android.graphics.ImageFormat;
import android.graphics.SurfaceTexture;
import android.hardware.camera2.CameraAccessException;
import android.hardware.camera2.CameraCaptureSession;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraDevice;
import android.hardware.camera2.CameraManager;
import android.hardware.camera2.CaptureRequest;
import android.hardware.camera2.params.OutputConfiguration;
import android.hardware.camera2.params.SessionConfiguration;
import android.hardware.camera2.params.StreamConfigurationMap;
import android.media.Image;
import android.media.ImageReader;
import android.os.Bundle;
import android.os.Handler;
import android.os.HandlerThread;
import android.util.Size;
import android.view.Gravity;
import android.view.Surface;
import android.view.TextureView;
import android.view.View;
import android.view.WindowManager;
import android.widget.Button;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.TextView;

import java.nio.ByteBuffer;
import java.util.Arrays;

/**
 * The QR scanner: the camera preview, and each frame's brightness plane handed to Rust
 * (Bridge.nativeFrame), which decodes it. When Rust finds a setup link it delivers it to the
 * app itself and this screen closes; the link never comes back to Java. Back or Cancel ends
 * the scan as cancelled.
 *
 * Camera2 directly (no AndroidX): a YUV ImageReader near 1280×720 next to the preview.
 */
public final class ScanActivity extends Activity {
    static final String EXTRA_ID = "dev.ensui.halite.scan_id";

    private static final int CAMERA_REQUEST = 1;
    /** Frames near this many pixels: enough for a QR code across a phone screen, quick to decode. */
    private static final int TARGET_PIXELS = 1280 * 720;

    private long id;
    /** The outcome went to Rust (found, failed or cancelled): report nothing more. */
    private boolean reported;

    private TextureView preview;
    private HandlerThread thread;
    private Handler handler;
    private CameraDevice camera;
    private CameraCaptureSession session;
    private ImageReader reader;
    /** The latest frame's brightness plane (it may show the secret: wiped on pause). */
    private byte[] luma;
    private volatile boolean found;

    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        // The QR code holds the secret: no screenshots, no Recents preview.
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
        id = getIntent().getLongExtra(EXTRA_ID, 0);
        if (saved != null) {
            // Recreated after the process died: the Rust side that asked is gone.
            reported = true;
            finish();
            return;
        }

        preview = new TextureView(this);
        preview.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);

        TextView hint = new TextView(this);
        hint.setText("Point the camera at the setup QR code");
        hint.setTextColor(Color.WHITE);
        hint.setTextSize(18);
        hint.setGravity(Gravity.CENTER);
        hint.setPadding(32, 32, 32, 16);

        Button cancel = new Button(this);
        cancel.setText("Cancel");
        cancel.setOnClickListener(v -> finish());

        LinearLayout bar = new LinearLayout(this);
        bar.setOrientation(LinearLayout.VERTICAL);
        bar.setBackgroundColor(0xB0000000);
        bar.setPadding(0, 0, 0, 48);
        bar.addView(hint);
        LinearLayout.LayoutParams centred = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        centred.gravity = Gravity.CENTER_HORIZONTAL;
        bar.addView(cancel, centred);

        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(Color.BLACK);
        root.addView(preview);
        root.addView(bar, new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM));
        setContentView(root);
    }

    @Override
    protected void onResume() {
        super.onResume();
        if (reported) return;
        if (checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
            start();
        } else {
            requestPermissions(new String[] {Manifest.permission.CAMERA}, CAMERA_REQUEST);
        }
    }

    @Override
    public void onRequestPermissionsResult(int request, String[] permissions, int[] results) {
        if (request != CAMERA_REQUEST) return;
        // onResume runs again after the permission dialog and starts the camera if allowed.
        if (results.length == 0 || results[0] != PackageManager.PERMISSION_GRANTED) {
            fail("Halite needs camera access to scan. You can allow it in Settings, or paste the setup link instead.");
        }
    }

    @Override
    protected void onPause() {
        stop();
        super.onPause();
    }

    @Override
    protected void onDestroy() {
        if (!reported) {
            reported = true;
            Bridge.report(id, Bridge.CANCELLED, "Cancelled.");
        }
        super.onDestroy();
    }

    private void fail(String message) {
        if (!reported) {
            reported = true;
            Bridge.report(id, Bridge.FAILED, message);
        }
        finish();
    }

    private void start() {
        if (camera != null) return;
        thread = new HandlerThread("halite-scan");
        thread.start();
        handler = new Handler(thread.getLooper());
        if (preview.isAvailable()) {
            open();
        } else {
            preview.setSurfaceTextureListener(new TextureView.SurfaceTextureListener() {
                @Override public void onSurfaceTextureAvailable(SurfaceTexture t, int w, int h) { open(); }
                @Override public void onSurfaceTextureSizeChanged(SurfaceTexture t, int w, int h) {}
                @Override public boolean onSurfaceTextureDestroyed(SurfaceTexture t) { return true; }
                @Override public void onSurfaceTextureUpdated(SurfaceTexture t) {}
            });
        }
    }

    private void stop() {
        if (session != null) { session.close(); session = null; }
        if (camera != null) { camera.close(); camera = null; }
        if (thread != null) {
            thread.quitSafely();
            try { thread.join(); } catch (InterruptedException ignored) { Thread.currentThread().interrupt(); }
            thread = null;
            handler = null;
        }
        if (reader != null) { reader.close(); reader = null; }
        if (luma != null) { Arrays.fill(luma, (byte) 0); luma = null; }
    }

    /** The back camera if there is one, else the first. */
    private static String chooseCamera(CameraManager cm) throws CameraAccessException {
        String[] ids = cm.getCameraIdList();
        for (String c : ids) {
            Integer facing = cm.getCameraCharacteristics(c).get(CameraCharacteristics.LENS_FACING);
            if (facing != null && facing == CameraCharacteristics.LENS_FACING_BACK) return c;
        }
        return ids.length > 0 ? ids[0] : null;
    }

    /** The YUV size closest to TARGET_PIXELS. */
    private static Size chooseSize(StreamConfigurationMap map) {
        Size best = null;
        for (Size s : map.getOutputSizes(ImageFormat.YUV_420_888)) {
            long d = Math.abs((long) s.getWidth() * s.getHeight() - TARGET_PIXELS);
            if (best == null || d < Math.abs((long) best.getWidth() * best.getHeight() - TARGET_PIXELS)) best = s;
        }
        return best;
    }

    private void open() {
        if (handler == null || camera != null) return;
        try {
            CameraManager cm = getSystemService(CameraManager.class);
            String cameraId = chooseCamera(cm);
            if (cameraId == null) { fail("This device has no camera."); return; }
            StreamConfigurationMap map =
                    cm.getCameraCharacteristics(cameraId).get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP);
            Size size = map == null ? null : chooseSize(map);
            if (size == null) { fail("The camera can't provide frames to scan."); return; }
            reader = ImageReader.newInstance(size.getWidth(), size.getHeight(), ImageFormat.YUV_420_888, 2);
            reader.setOnImageAvailableListener(this::onFrame, handler);
            cm.openCamera(cameraId, new CameraDevice.StateCallback() {
                @Override public void onOpened(CameraDevice c) { camera = c; startSession(c, size); }
                @Override public void onDisconnected(CameraDevice c) { c.close(); }
                @Override public void onError(CameraDevice c, int error) {
                    c.close();
                    runOnUiThread(() -> fail("The camera is in use or unavailable."));
                }
            }, handler);
        } catch (CameraAccessException | SecurityException e) {
            fail("The camera is unavailable: " + e.getMessage());
        }
    }

    private void startSession(CameraDevice c, Size size) {
        try {
            SurfaceTexture texture = preview.getSurfaceTexture();
            texture.setDefaultBufferSize(size.getWidth(), size.getHeight());
            Surface shown = new Surface(texture);
            Surface frames = reader.getSurface();
            CaptureRequest.Builder request = c.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW);
            request.addTarget(shown);
            request.addTarget(frames);
            request.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE);
            Handler h = handler;
            c.createCaptureSession(new SessionConfiguration(
                    SessionConfiguration.SESSION_REGULAR,
                    Arrays.asList(new OutputConfiguration(shown), new OutputConfiguration(frames)),
                    h::post,
                    new CameraCaptureSession.StateCallback() {
                        @Override public void onConfigured(CameraCaptureSession s) {
                            session = s;
                            try {
                                s.setRepeatingRequest(request.build(), null, h);
                            } catch (CameraAccessException | IllegalStateException e) {
                                runOnUiThread(() -> fail("The camera stopped: " + e.getMessage()));
                            }
                        }
                        @Override public void onConfigureFailed(CameraCaptureSession s) {
                            runOnUiThread(() -> fail("The camera couldn't start."));
                        }
                    }));
        } catch (CameraAccessException | IllegalStateException e) {
            runOnUiThread(() -> fail("The camera couldn't start: " + e.getMessage()));
        }
    }

    /** On the camera thread: hand the newest frame's brightness plane to Rust. */
    private void onFrame(ImageReader r) {
        Image image = r.acquireLatestImage();
        if (image == null) return;
        try {
            if (found) return;
            Image.Plane y = image.getPlanes()[0]; // Y: one byte per pixel
            ByteBuffer buffer = y.getBuffer();
            int length = buffer.remaining();
            if (luma == null || luma.length < length) luma = new byte[length];
            buffer.get(luma, 0, length);
            if (Bridge.nativeFrame(id, luma, length, image.getWidth(), image.getHeight(), y.getRowStride())) {
                found = true;
                runOnUiThread(() -> { reported = true; finish(); });
            }
        } finally {
            image.close();
        }
    }
}
