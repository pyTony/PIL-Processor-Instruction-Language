package org.pil.dineviewer;

import android.app.Activity;
import android.graphics.*;
import android.os.Bundle;
import android.text.*;
import android.view.*;
import android.widget.*;
import java.io.*;
import java.net.*;
import java.nio.ByteBuffer;
import java.util.ArrayDeque;
import java.util.concurrent.CountDownLatch;

public final class Viewer extends Activity {
    private final ArrayDeque<byte[]> queue = new ArrayDeque<>();
    private EditText code, keyboard;
    private Button connect;
    private TextView status;
    private Screen screen;
    private volatile Socket current;
    private boolean resume;

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setFitsSystemWindows(true);
        LinearLayout bar = new LinearLayout(this);
        code = new EditText(this);
        code.setHint("Session code");
        code.setSingleLine();
        code.setSaveEnabled(false);
        code.setInputType(InputType.TYPE_CLASS_NUMBER);
        code.setKeyListener(android.text.method.DigitsKeyListener.getInstance("0123456789-"));
        code.setRawInputType(InputType.TYPE_CLASS_NUMBER);
        code.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
        code.setTextSize(15);
        code.setFilters(new InputFilter[]{new InputFilter.LengthFilter(18)});
        bar.addView(code, new LinearLayout.LayoutParams(0,-2,1));
        connect = new Button(this);
        connect.setText("Connect");
        connect.setOnClickListener(v -> {
            if (current == null) startViewer();
            else disconnect();
        });
        bar.addView(connect);
        Button stop = new Button(this);
        stop.setText("Stop");
        stop.setOnClickListener(v -> {
            if (current!=null) new android.app.AlertDialog.Builder(this)
                .setMessage("Stop PIL? Shut down the guest first to avoid losing disk changes.")
                .setNegativeButton("Cancel",null)
                .setPositiveButton("Stop PIL",(dialog,which) -> enqueue(3,0,0,0)).show();
        });
        bar.addView(stop);
        root.addView(bar);
        status = new TextView(this);
        status.setText("Enter the digits shown by PIL on this phone.");
        root.addView(status);
        screen = new Screen();
        root.addView(screen,new LinearLayout.LayoutParams(-1,0,1));
        LinearLayout controls = new LinearLayout(this);
        String[] names = {"Esc","Tab","←","↑","↓","→","⌫","↵"};
        int[] keys = {27,9,258,256,257,259,8,13};
        for (int i=0;i<keys.length;i++) {
            Button button = new Button(this);
            button.setPadding(0,0,0,0);
            button.setText(names[i]);
            final int k=keys[i];
            button.setOnClickListener(v -> enqueue(1,0,k,0));
            controls.addView(button,new LinearLayout.LayoutParams(0,-2,1));
        }
        root.addView(controls);
        keyboard = new EditText(this);
        keyboard.setHint("Tap to type into guest");
        keyboard.setSingleLine();
        keyboard.setSaveEnabled(false);
        keyboard.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD
                | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        keyboard.setOnEditorActionListener((v,id,e) -> {
            if (e==null || e.getAction()==KeyEvent.ACTION_DOWN) enqueue(1,0,13,0);
            return true;
        });
        keyboard.addTextChangedListener(new TextWatcher() {
            public void beforeTextChanged(CharSequence s,int start,int count,int after) {}
            public void onTextChanged(CharSequence s,int start,int before,int count) {}
            public void afterTextChanged(Editable s) {
                if (s.length()==0) return;
                for (int i=0;i<s.length();i++) {
                    char c=s.charAt(i);
                    if (c>=32 && c<=126) enqueue(1,Character.isUpperCase(c)?1:0,c,0);
                }
                s.clear();
            }
        });
        root.addView(keyboard);
        setContentView(root);
    }

    private void startViewer() {
        String entered = code.getText().toString().trim();
        String digits = entered.matches("[0-9]{1,5}-[0-9]{12}") ? entered.replace("-", "") : entered;
        if (!digits.matches("[0-9]{13,17}")) {status.setText("Enter the port and 12 digits.");return;}
        int port = Integer.parseInt(digits.substring(0,digits.length()-12));
        if (port<1 || port>65535) {status.setText("Invalid port");return;}
        String pin = digits.substring(digits.length()-12);
        Socket socket = new Socket();
        current = socket;
        connect.setText("Disconnect");
        code.setEnabled(false);
        status.setText("Connecting…");
        screen.requestFocus();
        new Thread(() -> {
            try (Socket s=socket) {
                s.connect(new InetSocketAddress("127.0.0.1",port),2000);
                s.setSoTimeout(5000);
                s.setTcpNoDelay(true);
                DataOutputStream out=new DataOutputStream(new BufferedOutputStream(s.getOutputStream()));
                DataInputStream in=new DataInputStream(new BufferedInputStream(s.getInputStream()));
                out.writeBytes("DDS1"+pin);
                out.flush();
                if (in.readInt()!=0x44445331) throw new IOException();
                runOnUiThread(() -> {if (current==s) status.setText("Connected");});
                byte[] raw=null;
                int[] rgb=null;
                while (current==s) {
                    long start=android.os.SystemClock.elapsedRealtime();
                    synchronized(queue) {
                        if (current!=s) break;
                        int n=Math.min(32,queue.size());
                        out.writeByte(n);
                        while (n-->0) out.write(queue.removeFirst());
                    }
                    out.flush();
                    int w=in.readUnsignedShort(), h=in.readUnsignedShort();
                    if (w!=0 || h!=0) {
                        if (w==0 || h==0 || w>4096 || h>4096 || w*h>4194304) throw new IOException();
                        if (rgb==null || rgb.length!=w*h) {
                            raw=new byte[w*h*4];
                            rgb=new int[w*h];
                        }
                        in.readFully(raw);
                        ByteBuffer.wrap(raw).asIntBuffer().get(rgb);
                        final int[] pixels=rgb;
                        CountDownLatch shown=new CountDownLatch(1);
                        runOnUiThread(() -> {
                            if (current==s) screen.update(w,h,pixels);
                            shown.countDown();
                        });
                        shown.await();
                    }
                    Thread.sleep(Math.max(1,33-(android.os.SystemClock.elapsedRealtime()-start)));
                }
            } catch (IOException | InterruptedException ignored) {
                runOnUiThread(() -> {
                    if (current==socket) {
                        disconnect();
                        status.setText("Disconnected. Check the Termux session code and reconnect.");
                    }
                });
            }
        },"Dine Display").start();
    }

    private void disconnect() {
        Socket socket=current;
        current=null;
        if (socket!=null) try {socket.close();} catch (IOException ignored) {}
        synchronized(queue) {queue.clear();}
        connect.setText("Connect");
        code.setEnabled(true);
        status.setText("Disconnected");
        screen.bitmap=null;
        screen.invalidate();
    }

    @Override protected void onStop() {
        resume=current!=null;
        disconnect();
        super.onStop();
    }
    @Override protected void onStart() {
        super.onStart();
        if (resume) {resume=false;startViewer();}
    }

    private void enqueue(int type,int flags,int x,int y) {
        if (current==null) return;
        synchronized(queue) {
            if (queue.size()>=128) {
                if (type!=2 || flags!=0) return;
                queue.removeLast();
            }
            queue.add(new byte[]{(byte)type,(byte)flags,(byte)(x>>8),(byte)x,(byte)(y>>8),(byte)y});
        }
    }

    @Override public boolean dispatchKeyEvent(KeyEvent e) {
        if (current==null || e.getAction()!=KeyEvent.ACTION_DOWN) return super.dispatchKeyEvent(e);
        int k=e.getKeyCode(), x=0;
        switch (k) {
            case KeyEvent.KEYCODE_ENTER: x=13; break;
            case KeyEvent.KEYCODE_DEL: x=8; break;
            case KeyEvent.KEYCODE_ESCAPE: x=27; break;
            case KeyEvent.KEYCODE_TAB: x=9; break;
            case KeyEvent.KEYCODE_DPAD_UP: x=256; break;
            case KeyEvent.KEYCODE_DPAD_DOWN: x=257; break;
            case KeyEvent.KEYCODE_DPAD_LEFT: x=258; break;
            case KeyEvent.KEYCODE_DPAD_RIGHT: x=259; break;
            case KeyEvent.KEYCODE_MOVE_HOME: x=260; break;
            case KeyEvent.KEYCODE_MOVE_END: x=261; break;
            case KeyEvent.KEYCODE_PAGE_UP: x=262; break;
            case KeyEvent.KEYCODE_PAGE_DOWN: x=263; break;
            case KeyEvent.KEYCODE_INSERT: x=264; break;
            case KeyEvent.KEYCODE_FORWARD_DEL: x=265; break;
            default:
                if (k>=KeyEvent.KEYCODE_F1 && k<=KeyEvent.KEYCODE_F12) x=273+k-KeyEvent.KEYCODE_F1;
                else {
                    x=e.getUnicodeChar(e.isShiftPressed()?KeyEvent.META_SHIFT_ON:0);
                    if (x<32 || x>126) return super.dispatchKeyEvent(e);
                }
        }
        int flags=(e.isShiftPressed()?1:0)|(e.isCtrlPressed()?2:0)|(e.isAltPressed()?4:0);
        if (x<273 || flags==0) enqueue(1,flags,x,0);
        return true;
    }

    private final class Screen extends View {
        Bitmap bitmap;
        final Rect dst=new Rect();
        Screen() {super(Viewer.this);setFocusableInTouchMode(true);}
        void update(int w,int h,int[] pixels) {
            if (bitmap==null || bitmap.getWidth()!=w || bitmap.getHeight()!=h)
                bitmap=Bitmap.createBitmap(w,h,Bitmap.Config.ARGB_8888);
            bitmap.setPixels(pixels,0,w,0,0,w,h);
            invalidate();
        }
        @Override protected void onDraw(Canvas c) {
            c.drawColor(Color.BLACK);
            if (bitmap==null) return;
            int w=bitmap.getWidth(),h=bitmap.getHeight();
            float scale=Math.min((float)getWidth()/w,(float)getHeight()/h);
            if (scale>=1) scale=(int)scale;
            int dw=Math.round(w*scale),dh=Math.round(h*scale);
            int x=(getWidth()-dw)/2,y=(getHeight()-dh)/2;
            dst.set(x,y,x+dw,y+dh);
            c.drawBitmap(bitmap,null,dst,null);
        }
        @Override public boolean onTouchEvent(MotionEvent e) {
            if (bitmap==null || dst.isEmpty()) return false;
            int action=e.getActionMasked();
            if (action==MotionEvent.ACTION_DOWN && !dst.contains((int)e.getX(),(int)e.getY())) return false;
            int x=(int)((e.getX()-dst.left)*65536/dst.width());
            int y=(int)((e.getY()-dst.top)*65536/dst.height());
            int down=action==MotionEvent.ACTION_UP || action==MotionEvent.ACTION_CANCEL?0:1;
            enqueue(2,down,Math.min(65535,Math.max(0,x)),Math.min(65535,Math.max(0,y)));
            return true;
        }
    }
}
