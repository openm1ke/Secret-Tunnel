package dev.secrettunnel.android

import android.app.Activity
import android.app.AlertDialog
import android.content.Context
import android.text.Editable
import android.text.InputType
import android.text.TextWatcher
import android.view.View
import android.view.WindowManager
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.ScrollView
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicBoolean

internal object KeyUnlockDialog {
    fun show(activity:Activity,uiContext:Context,store:SettingsStore):AlertDialog {
        fun dp(value:Int)=(value*uiContext.resources.displayMetrics.density).toInt()
        val closed=AtomicBoolean(false)
        var state:JSONObject?=null
        var working=true
        val body=LinearLayout(uiContext).apply {
            orientation=LinearLayout.VERTICAL;setPadding(dp(24),dp(12),dp(24),dp(8))
            importantForAutofill=View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS
        }
        val status=TextView(uiContext).apply {
            text=tr("Проверяем ключ…");textSize=16f
            accessibilityLiveRegion=View.ACCESSIBILITY_LIVE_REGION_POLITE
        }
        val phrase=EditText(uiContext).apply {
            hint=tr("Парольная фраза ключа");contentDescription=hint
            inputType=InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
            imeOptions=EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING or EditorInfo.IME_ACTION_DONE
            isSaveEnabled=false;importantForAutofill=View.IMPORTANT_FOR_AUTOFILL_NO
            setSingleLine(true);minHeight=dp(48);visibility=View.GONE
        }
        val hint=TextView(uiContext).apply {
            text=tr("Парольная фраза не сохраняется в настройках. После закрытия приложения ключ нужно разблокировать снова. Уже открытое SSH-соединение при забывании разблокировки продолжает работать.")
            textSize=13f;setPadding(0,dp(12),0,0)
        }
        val error=TextView(uiContext).apply { textSize=14f;accessibilityLiveRegion=View.ACCESSIBILITY_LIVE_REGION_POLITE }
        body.addView(status);body.addView(phrase);body.addView(hint);body.addView(error)
        val scroll=ScrollView(uiContext).apply { addView(body) }
        val dialog=AlertDialog.Builder(uiContext).setTitle(tr("Парольная фраза ключа")).setView(scroll)
            .setNegativeButton(tr("Закрыть"),null).setPositiveButton(tr("Разблокировать ключ"),null).create()
        fun render() {
            val encrypted=state?.optBoolean("encrypted")==true
            val unlocked=state?.optBoolean("unlocked")==true
            val message=when {
                working -> tr("Проверяем ключ…")
                state==null -> tr("Не удалось получить состояние ключа.")
                !encrypted -> tr("Ключ не требует парольной фразы")
                unlocked -> tr("Ключ разблокирован до перезапуска приложения")
                else -> tr("Введите парольную фразу ключа")
            }
            if(status.text.toString()!=message)status.text=message
            hint.visibility=if(state!=null)View.VISIBLE else View.GONE
            val explanation=if(encrypted)tr("Парольная фраза не сохраняется в настройках. После закрытия приложения ключ нужно разблокировать снова. Уже открытое SSH-соединение при забывании разблокировки продолжает работать.")
                else tr("Ключ хранится зашифрованным в Android Keystore. Дополнительная парольная фраза для этого файла не требуется.")
            if(hint.text.toString()!=explanation)hint.text=explanation
            phrase.visibility=if(encrypted&&!unlocked)View.VISIBLE else View.GONE
            phrase.isEnabled=!working
            dialog.getButton(AlertDialog.BUTTON_POSITIVE)?.apply {
                minHeight=dp(48)
                val title=if(unlocked&&encrypted)tr("Забыть") else tr("Разблокировать ключ")
                if(text.toString()!=title)text=title
                contentDescription=if(unlocked&&encrypted)tr("Забыть разблокировку") else tr("Разблокировать ключ")
                isEnabled=!working&&encrypted&&(unlocked||phrase.text.isNotEmpty())
            }
        }
        fun task(action:()->JSONObject) {
            working=true;error.text="";render()
            Thread {
                val result=runCatching(action)
                activity.runOnUiThread {
                    if(closed.get()||activity.isFinishing||activity.isDestroyed)return@runOnUiThread
                    working=false
                    result.onSuccess { state=it }.onFailure { error.text=tr(it.message?:"Не удалось получить состояние ключа.") }
                    render()
                }
            }.start()
        }
        phrase.addTextChangedListener(object:TextWatcher {
            override fun beforeTextChanged(s:CharSequence?,start:Int,count:Int,after:Int){}
            override fun onTextChanged(s:CharSequence?,start:Int,before:Int,count:Int){render()}
            override fun afterTextChanged(s:Editable?){}
        })
        dialog.setOnDismissListener { closed.set(true);phrase.text.clear() }
        dialog.setOnShowListener {
            dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener {
                if(working)return@setOnClickListener
                if(state?.optBoolean("unlocked")==true)task {
                    SshKeyAccess.forget(state!!.getString("fingerprint"));SshKeyAccess.state(store)
                } else {
                    val editable=phrase.text
                    val chars=CharArray(editable.length) { editable[it] }
                    phrase.text.clear()
                    (activity.getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager).hideSoftInputFromWindow(phrase.windowToken,0)
                    task { SshKeyAccess.unlock(store,chars) }
                }
            }
            task { SshKeyAccess.state(store) }
        }
        dialog.show()
        dialog.window?.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE)
        return dialog
    }
}
