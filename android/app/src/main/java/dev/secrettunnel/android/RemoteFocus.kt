package dev.secrettunnel.android

import android.app.AlertDialog
import android.graphics.Color
import android.graphics.Rect
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.LayerDrawable
import android.view.View
import android.view.ViewGroup
import android.view.ViewTreeObserver
import android.widget.EditText
import android.widget.ListView
import android.widget.ScrollView
import android.widget.TextView
import kotlin.math.roundToInt

/** Draw above the focused control, without replacing ripples, checked states or edit cursors. */
internal class RemoteFocus(private val decor: View) {
    private val density = decor.resources.displayMetrics.density
    private fun px(dp: Int) = (dp * density).roundToInt()
    private fun line(color: Int, width: Int, radius: Int) = GradientDrawable().apply {
        setColor(Color.TRANSPARENT)
        cornerRadius = px(radius).toFloat()
        setStroke(px(width), color)
    }
    // Both edges stay visible on primary actions and on light or dark panels.
    private val ring = LayerDrawable(arrayOf(
        line(Color.rgb(13, 38, 82), 5, 13),
        line(Color.WHITE, 2, 11),
        line(Color.rgb(22, 94, 238), 2, 8),
    )).apply {
        setLayerInset(1, px(2), px(2), px(2), px(2))
        setLayerInset(2, px(4), px(4), px(4), px(4))
    }
    private var target: View? = null
    private val layout = View.OnLayoutChangeListener { v, _, _, _, _, _, _, _, _ -> resize(v) }
    private val window = ViewTreeObserver.OnWindowFocusChangeListener { active ->
        show(if (active) decor.findFocus() else null)
    }
    private val focus = ViewTreeObserver.OnGlobalFocusChangeListener { _, current -> show(current) }
    private val mode = ViewTreeObserver.OnTouchModeChangeListener { touch ->
        show(if (touch) null else decor.findFocus())
    }

    private fun resize(view: View) {
        ring.setBounds(0, 0, view.width, view.height)
    }

    private fun show(next: View?) {
        val view = next?.takeIf { !decor.isInTouchMode && decor.hasWindowFocus() && it.isAction() }
        if (view === target) return
        target?.let { it.removeOnLayoutChangeListener(layout); it.overlay.remove(ring) }
        target = view
        view?.let {
            resize(it)
            it.overlay.add(ring)
            it.addOnLayoutChangeListener(layout)
        }
    }

    fun attach() {
        decor.viewTreeObserver.addOnWindowFocusChangeListener(window)
        decor.viewTreeObserver.addOnGlobalFocusChangeListener(focus)
        decor.viewTreeObserver.addOnTouchModeChangeListener(mode)
        show(decor.findFocus())
    }

    fun detach() {
        show(null)
        decor.viewTreeObserver.takeIf { it.isAlive }?.let {
            it.removeOnWindowFocusChangeListener(window)
            it.removeOnGlobalFocusChangeListener(focus)
            it.removeOnTouchModeChangeListener(mode)
        }
    }
}

/** Dialogs have their own window and focus tree. */
internal fun AlertDialog.showWithRemoteFocus() {
    show()
    val decor = window?.decorView ?: return
    val indicator = RemoteFocus(decor)
    indicator.attach()
    decor.addOnAttachStateChangeListener(object : View.OnAttachStateChangeListener {
        override fun onViewAttachedToWindow(view: View) = Unit
        override fun onViewDetachedFromWindow(view: View) {
            indicator.detach()
            view.removeOnAttachStateChangeListener(this)
        }
    })
    // A dialog starts in touch mode until its window is attached on some TV builds.
    decor.post {
        if (isShowing && !decor.isInTouchMode && decor.findFocus() !is android.widget.Button)
            getButton(AlertDialog.BUTTON_NEGATIVE)?.requestFocus()
    }
}

internal fun View.isAction() = isClickable || isLongClickable || this is EditText ||
    (isFocusable && this !is ListView && (this !is ScrollView || id != View.NO_ID))

/** Keys never contain editable values. A translated title or duplicate action alone is ambiguous. */
internal class FocusMemory {
    private data class Place(val key: String, val type: String, val path: List<Int>, val top: Int)
    private val pages = mutableMapOf<String, Place>()

    private fun View.key(): String = when {
        id != View.NO_ID -> "id:$id"
        tag is String -> "tag:$tag"
        this is EditText -> ""
        !contentDescription.isNullOrBlank() -> "description:$contentDescription"
        this is TextView -> "label:$text"
        else -> ""
    }

    fun remember(page: String, root: View, scroll: ScrollView?) {
        if (page.isEmpty() || root.isInTouchMode) return
        val focused = root.findFocus()?.takeIf { it.isAction() } ?: return
        val indices = mutableListOf<Int>()
        var node = focused
        while (node !== root) {
            val parent = node.parent as? ViewGroup ?: return
            indices.add(parent.indexOfChild(node))
            node = parent
        }
        pages[page] = Place(focused.key(), focused.javaClass.name, indices.reversed(), scroll?.scrollY ?: 0)
    }

    fun restore(page: String, root: View, scroll: ScrollView?): Boolean {
        val saved = pages[page] ?: return false
        var item: View? = root
        for (index in saved.path) item = (item as? ViewGroup)?.getChildAt(index)
        fun matches(v: View) = v.javaClass.name == saved.type && v.key() == saved.key && v.isEnabled && v.isShown
        val target = item?.takeIf(::matches) ?: if (saved.key.isNotEmpty()) {
            val candidates = ArrayList<View>()
            root.addFocusables(candidates, View.FOCUS_FORWARD, View.FOCUSABLES_ALL)
            candidates.singleOrNull(::matches)
        } else null
        if (target == null || !target.requestFocus()) return false
        target.post {
            if (target.isAttachedToWindow && target.isFocused) {
                scroll?.scrollTo(0, saved.top)
                target.requestRectangleOnScreen(Rect(0, 0, target.width, target.height), true)
            }
        }
        return true
    }
}
