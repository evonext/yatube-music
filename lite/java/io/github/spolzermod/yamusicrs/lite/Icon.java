package io.github.spolzermod.yamusicrs.lite;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.RectF;
import android.view.MotionEvent;
import android.view.View;

/** Круглая кнопка со значком. Значки рисуются линиями: картинок в приложении нет. */
final class Icon extends View {
    static final int PLAY = 0, PAUSE = 1, NEXT = 2, PREV = 3, HEART = 4, BROKEN = 5, MORE = 6, SHUFFLE = 7;
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Path path = new Path();
    private int kind;
    private int ink = 0xFFFFFFFF;
    private int fill;

    Icon(Context c, int kind, int fill) {
        super(c);
        this.kind = kind;
        this.fill = fill;
        setClickable(true);
        setFocusable(true);
    }

    void set(int kind, int ink) {
        if (this.kind != kind || this.ink != ink) {
            this.kind = kind;
            this.ink = ink;
            invalidate();
        }
    }

    @Override
    public boolean onTouchEvent(MotionEvent e) {
        boolean r = super.onTouchEvent(e);
        invalidate();
        return r;
    }

    @Override
    protected void onDraw(Canvas c) {
        float w = getWidth(), h = getHeight(), r = Math.min(w, h) / 2;
        c.translate(w / 2, h / 2);
        paint.setStyle(Paint.Style.FILL);
        int back = isPressed() || isFocused() ? 0x44FFFFFF : fill;
        if (back != 0) {
            paint.setColor(fill == 0 || (fill >>> 24) < 255 ? back : fill);
            c.drawCircle(0, 0, isPressed() ? r * 0.94f : r, paint);
        }
        paint.setColor(ink);
        // Дальше координаты от −12 до 12.
        float k = r * 0.52f / 12;
        c.scale(k, k);
        path.reset();
        switch (kind) {
            case PLAY:
                triangle(-7, 10, 11);
                break;
            case PAUSE:
                path.addRect(-8, -10, -2.500f, 10, Path.Direction.CW);
                path.addRect(2.500f, -10, 8, 10, Path.Direction.CW);
                break;
            case NEXT:
                triangle(-10, 6, 10);
                path.addRect(6, -10, 10, 10, Path.Direction.CW);
                break;
            case PREV:
                c.scale(-1, 1);
                triangle(-10, 6, 10);
                path.addRect(6, -10, 10, 10, Path.Direction.CW);
                break;
            case MORE:
                for (int i = -1; i <= 1; i++) {
                    path.addCircle(0, i * 8, 2.200f, Path.Direction.CW);
                }
                break;
            case SHUFFLE:
                stroke();
                path.moveTo(-11, -6);
                path.cubicTo(0, -6, 0, 6, 10, 6);
                path.moveTo(-11, 6);
                path.cubicTo(0, 6, 0, -6, 10, -6);
                path.moveTo(6, -10);
                path.lineTo(10, -6);
                path.lineTo(6, -2);
                path.moveTo(6, 2);
                path.lineTo(10, 6);
                path.lineTo(6, 10);
                break;
            default:
                path.moveTo(0, 10);
                path.cubicTo(-16, 0, -11, -11, -5, -9);
                path.cubicTo(-2, -9, 0, -6, 0, -5);
                path.cubicTo(0, -6, 2, -9, 5, -9);
                path.cubicTo(11, -11, 16, 0, 0, 10);
                path.close();
                if (kind == BROKEN) {
                    stroke();
                    path.moveTo(-11, -11);
                    path.lineTo(11, 11);
                }
        }
        c.drawPath(path, paint);
    }

    private void stroke() {
        paint.setStyle(Paint.Style.STROKE);
        paint.setStrokeWidth(2.200f);
        paint.setStrokeCap(Paint.Cap.ROUND);
    }

    private void triangle(float left, float right, float half) {
        path.moveTo(left, -half);
        path.lineTo(right, 0);
        path.lineTo(left, half);
        path.close();
    }
}
