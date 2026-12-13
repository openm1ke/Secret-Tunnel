package dev.secrettunnel.android

import android.app.AlertDialog
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.OpenableColumns
import android.text.InputType
import android.view.View
import android.widget.*
import androidx.core.view.WindowCompat
import org.json.JSONObject
import java.io.File
import java.text.DateFormat
import java.util.Date

/** A retained worker owns only the application context and sandbox files. */
internal class DriveSession(context: Context) {
    private val context = context.applicationContext
    val store = SettingsStore(this.context)
    val root = File(context.noBackupFilesDir, "drive-v1").apply { mkdirs() }
    var server = store.activeProxy?.serverId ?: store.servers().firstOrNull()?.id.orEmpty()
    var page: JSONObject? = null
    var folder: String? = null
    var trash = false
    var query = ""
    var busy = false
    var message = ""
    var changed: (() -> Unit)? = null
    val cancelled=java.util.concurrent.atomic.AtomicBoolean(false)
    var abandoned=false
    var readyExport: Pair<File,String>? = null
    var waitingExport: Pair<File,String>? = null
    var pickerUpload = true
    var versionTarget: String? = null
    var backupPhrase = ""
    private val main = Handler(Looper.getMainLooper())
    fun inputDirectory(id:String=server)=File(root,"imports/"+java.security.MessageDigest.getInstance("SHA-256").digest(id.toByteArray()).joinToString(""){ "%02x".format(it) })
    private fun notifyChange() { main.post { changed?.invoke() } }
    fun run(label: String, request: JSONObject, input: (() -> Unit)? = null, export: Pair<File,String>? = null) {
        if (busy || server.isEmpty()) return
        val id = server
        cancelled.set(false); busy = true; message = label; notifyChange()
        Thread {
            try {
                input?.invoke()
                check(!cancelled.get()) { tr("Передача остановлена") }
                NativeBridge.requireAvailable()
                val value = store.withSshConfig(store.route(id)) {
                    JSONObject(NativeBridge.drive(it.toString(), request.toString(), root.path))
                }
                check(!value.has("error")) { value.optString("error") }
                if(request.optString("op")=="enqueue"){
                    check(!cancelled.get()) { tr("Передача остановлена") }
                    val queued=store.withSshConfig(store.route(id)){JSONObject(NativeBridge.drive(it.toString(),JSONObject().put("op","run_queue").toString(),root.path))}
                    check(!queued.has("error")){queued.optString("error")}
                }
                if (request.optString("op") == "page") { page = value; message = "" }
                else if (export != null) { readyExport = export; message = tr("Файл готов к сохранению.") }
                else {
                    val refreshed = store.withSshConfig(store.route(id)) {
                        JSONObject(NativeBridge.drive(it.toString(), JSONObject().put("op","page").toString(), root.path))
                    }
                    check(!refreshed.has("error")) { refreshed.optString("error") }
                    page = refreshed; message = tr("Готово")
                }
            } catch (error: Exception) {
                if (request.optString("op") == "page") page = null
                message = ConnectionMessages.describe(error.message ?: tr("Не удалось выполнить файловую операцию."))
                export?.first?.delete()
                if(request.optString("op") in setOf("enqueue","run_queue","discard"))runCatching{
                    page=store.withSshConfig(store.route(id)){JSONObject(NativeBridge.drive(it.toString(),JSONObject().put("op","page").toString(),root.path))}
                }
            } finally {
                val last=page
                if(last!=null&&last.isNull("queue"))inputDirectory(id).deleteRecursively()
                busy = false; if(abandoned){readyExport?.first?.delete();readyExport=null}; notifyChange() }
        }.start()
    }
    fun refresh() = run(tr("Читаем каталог…"), JSONObject().put("op","page"))
}

/** Native document pickers keep file contents out of Intent extras and the key vault. */
class DriveActivity : LocalizedActivity() {
    private lateinit var session: DriveSession
    private lateinit var palette: Palette
    private lateinit var body: LinearLayout
    private lateinit var scroll: ScrollView
    private var pickerUpload: Boolean
        get() = session.pickerUpload
        set(value) { session.pickerUpload = value }
    private var versionTarget: String?
        get() = session.versionTarget
        set(value) { session.versionTarget = value }
    private var backupPhrase: String
        get() = session.backupPhrase
        set(value) { session.backupPhrase = value }
    private var status: TextView? = null
    private val main = Handler(Looper.getMainLooper())
    private val tick = object: Runnable {
        override fun run() {
            if (session.busy) runCatching {
                val p = JSONObject(NativeBridge.driveProgress(false))
                if (p.optLong("total") > 0) status?.text = tr("Отправлено {0} из {1}", bytes(p.optLong("done")), bytes(p.optLong("total")))
                p.optJSONObject("queue")?.let { q->
                    status?.text=tr("Завершено {0} из {1}",q.optInt("completed"),q.optInt("count"))+"\n"+q.optString("name")+"\n"+tr("Отправлено {0} из {1}",bytes(p.optLong("done")),bytes(p.optLong("total")))
                }
            }
            main.postDelayed(this, 750)
        }
    }
    private fun dp(value:Int) = (value * resources.displayMetrics.density).toInt()
    override fun onCreate(state:Bundle?) {
        val dark=SettingsStore(this).appearance.isDark(resources.configuration)
        setTheme(if(dark) R.style.Theme_SecretTunnel_Dark else R.style.Theme_SecretTunnel_Light)
        super.onCreate(state)
        palette=if(dark)Palette.dark else Palette.light
        session=lastNonConfigurationInstance as? DriveSession ?: DriveSession(applicationContext)
        window.statusBarColor=palette.background;window.navigationBarColor=palette.background
        WindowCompat.getInsetsController(window,window.decorView).apply {isAppearanceLightStatusBars=!dark;isAppearanceLightNavigationBars=!dark}
        session.abandoned=false
        session.changed={if(!isDestroyed&&!isFinishing){render(); offerExport()}}
        render()
        if(session.page==null&&!session.busy)session.refresh()
    }
    override fun onRetainNonConfigurationInstance():Any=session
    override fun onResume(){super.onResume(); main.post(tick)}
    override fun onPause(){main.removeCallbacks(tick);super.onPause()}
    override fun onDestroy(){
        session.changed=null
        if(isFinishing){session.abandoned=true;session.cancelled.set(true);runCatching{session.cancelled.set(true);NativeBridge.driveProgress(true)}}
        if(!isChangingConfigurations)backupPhrase=""
        if(!isChangingConfigurations&&!session.busy){session.readyExport?.first?.delete();session.readyExport=null;session.waitingExport?.first?.delete();session.waitingExport=null}
        super.onDestroy()
    }
    private fun column()=LinearLayout(this).apply{orientation=LinearLayout.VERTICAL}
    private fun text(value:String,size:Float=15f)=TextView(this).apply{
        text=value;textSize=size;setTextColor(palette.text);setPadding(dp(4),dp(8),dp(4),dp(8))
    }
    private fun button(value:String, enabled:Boolean=!session.busy, action:()->Unit)=Button(this).apply{
        text=value;isEnabled=enabled;minHeight=dp(48);isAllCaps=false
        setTextColor(palette.accent);background=android.graphics.drawable.GradientDrawable().apply{setColor(palette.raised);cornerRadius=dp(14).toFloat();setStroke(dp(1),palette.border)}
        setPadding(dp(12),dp(8),dp(12),dp(8));alpha=if(enabled)1f else .45f;setOnClickListener{action()}
    }
    private fun add(view:View){body.addView(view,LinearLayout.LayoutParams(-1,-2).apply{bottomMargin=dp(8)})}
    private fun render(){
        val position=if(::scroll.isInitialized)scroll.scrollY else 0
        body=column().apply{setPadding(dp(20),dp(18),dp(20),dp(28));setBackgroundColor(palette.background)}
        scroll=ScrollView(this).apply{isFillViewport=true;addView(body)}
        setContentView(scroll)
        add(button("‹ "+tr("Ещё")){finish()}.apply{background=null})
        add(text("Drive",28f))
        val servers=session.store.servers()
        if(servers.isEmpty()){add(text(tr("Добавьте сервер в разделе «Серверы».")));return}
        val spinner=Spinner(this).apply {
            adapter=ArrayAdapter(this@DriveActivity,android.R.layout.simple_spinner_dropdown_item,servers.map{it.name})
            isEnabled=!session.busy;contentDescription=tr("Сервер")
            setSelection(servers.indexOfFirst{it.id==session.server}.coerceAtLeast(0))
            onItemSelectedListener=object:AdapterView.OnItemSelectedListener{
                override fun onNothingSelected(parent:AdapterView<*>?){}
                override fun onItemSelected(parent:AdapterView<*>?,view:View?,position:Int,id:Long){
                    val next=servers[position].id
                    if(next!=session.server){session.server=next;session.folder=null;session.page=null;session.trash=false;session.refresh()}
                }
            }
        }
        add(spinner)
        add(button(tr("Обновить список")){session.refresh()})
        status=text(session.message).apply{visibility=if(session.message.isEmpty())View.GONE else View.VISIBLE;accessibilityLiveRegion=View.ACCESSIBILITY_LIVE_REGION_POLITE};add(status!!)
        if(session.busy){add(ProgressBar(this));add(button(tr("Остановить"),true){session.cancelled.set(true);NativeBridge.driveProgress(true)});return}
        val page=session.page
        if(page==null){
            add(button(tr("Настроить файлы")){session.run(tr("Настраиваем файлы на сервере…"),JSONObject().put("op","setup"))})
            add(button(tr("Проверить ключи SSH")){unlock()})
            return
        }
        val cap=page.optJSONObject("capacity")
        add(text(tr("Занято {0} из {1}",bytes(page.optLong("reserved_bytes")),bytes(page.optLong("limit_bytes")))))
        if(cap!=null)add(text(tr("Доступно для загрузки · {0}",bytes(cap.optLong("available_bytes")))))
        val locked=page.optString("folder_error").let{it.isNotEmpty()&&it!="null"}
        val needsKey=page.optBoolean("needs_key")
        val key=page.optJSONObject("key_info")

        if(needsKey||locked){
            add(text(tr("Если у вас уже есть файлы на сервере, восстановите ключ с первого компьютера. Новый ключ их не откроет.")))
            add(button(tr("Доступ с других устройств")){confirm(tr("Включить доступ по SSH"),tr("Для пустого Drive создадим ключ. Если файлы уже загружены, сначала перенесите резервную копию ключа.")){
                session.run(tr("Настраиваем доступ по SSH…"),JSONObject().put("op","bind"))
            }})
            add(button(tr("Восстановить ключ")){password(false)})
            return
        }
        add(button(tr("Ключ файлов")){AlertDialog.Builder(this).setTitle(tr("Доступ по SSH включён")).setMessage(key?.optString("fingerprint").orEmpty())
            .setNegativeButton(tr("Закрыть"),null).setPositiveButton(tr("Резервная копия ключа")){_,_->password(true)}.show()})
        add(button(if(session.trash)tr("Мои файлы") else tr("Корзина")){session.trash=!session.trash;render()})
        val queue=page.optJSONObject("queue")
        if(queue!=null){
            add(text(tr("Очередь загрузки"),21f))
            add(text(tr("Завершено {0} из {1}",queue.optInt("completed"),queue.optInt("count"))))
            add(button(tr("Продолжить очередь")){session.run(tr("Отправка в Drive…"),JSONObject().put("op","run_queue"))})
            add(button(tr("Удалить очередь")){confirm(tr("Удалить очередь"),tr("Удалить очередь и незавершённую отправку? Уже загруженные файлы сохранятся.")){
                session.run(tr("Отменяем отправку…"),JSONObject().put("op","discard"))
            }})
        }
        if(queue==null&&!page.isNull("pending")){
            add(text(tr("Есть приостановленная отправка.")))
            add(button(tr("Продолжить")){session.run(tr("Отправка в Drive…"),JSONObject().put("op","resume"))})
            add(button(tr("Отменить отправку")){confirm(tr("Отменить отправку"),tr("Незавершённый файл будет удалён.")){
                session.run(tr("Отменяем отправку…"),JSONObject().put("op","discard"))
            }})
        }
        val folders=page.optJSONObject("folders") ?: JSONObject()
        if(!session.trash){
            val current=session.folder
            add(text(if(current==null)tr("Мои файлы") else folders.optJSONObject(current)?.optString("name") ?: tr("Папка"),21f))
            if(current!=null)add(button("↑ "+tr("Назад")){session.folder=nullable(folders.optJSONObject(current),"parent");render()})
            val tools=LinearLayout(this).apply{orientation=LinearLayout.HORIZONTAL;isBaselineAligned=false}
            fun tool(label:String,action:()->Unit){tools.addView(button(label,page.isNull("pending"),action).apply{minHeight=dp(56)},LinearLayout.LayoutParams(0,-2,1f).apply{marginEnd=dp(4)})}
            tool(tr("Отправить файлы")){versionTarget=null;pick(true)}
            tool(tr("Папку")){versionTarget=null;startActivityForResult(Intent(Intent.ACTION_OPEN_DOCUMENT_TREE),13)}
            tool(tr("Новая папка")){nameDialog(tr("Новая папка")){name->edit(JSONObject().put("op","create").put("name",name).put("parent",current?:JSONObject.NULL))}}
            add(tools)
            folders.keys().asSequence().filter{nullable(folders.optJSONObject(it),"parent")==current}.sortedBy{folders.optJSONObject(it)?.optString("name")}.forEach{id->
                val folder=folders.getJSONObject(id)
                val row=LinearLayout(this).apply{orientation=LinearLayout.HORIZONTAL}
                row.addView(button("📁 "+folder.getString("name")){session.folder=id;render()},LinearLayout.LayoutParams(0,-2,1f))
                row.addView(button("⋮"){folderActions(id,folder)}.apply{contentDescription=tr("Действия")},LinearLayout.LayoutParams(dp(48),-2).apply{marginStart=dp(4)});add(row)
            }
        }
        add(button(tr("Поиск по имени")){nameDialog(tr("Поиск по имени"),session.query){session.query=it;render()}})
        if(session.query.isNotEmpty())add(button(tr("Сбросить поиск")){session.query="";render()})
        val files=page.optJSONArray("files")
        val trash=page.optJSONObject("trash")?:JSONObject()
        val versions=page.optJSONObject("versions")?:JSONObject()
        val archived=versions.keys().asSequence().flatMap { id->val a=versions.getJSONArray(id);(0 until a.length()).map{a.getString(it)}.asSequence() }.toSet()
        val rows=(0 until (files?.length()?:0)).map{files!!.getJSONObject(it)}
            .filter{it.getString("id") !in archived && trash.has(it.getString("id"))==session.trash}
            .filter{session.trash||nullable(it,"folder")==session.folder}
            .filter{session.query.isEmpty()||it.optString("name").contains(session.query,true)}
            .sortedBy{it.optString("name").lowercase()}
        if(rows.isEmpty())add(text(tr("Файлов пока нет.")))
        for(file in rows){
            val row=column()
            val name=file.optString("name").takeUnless{it=="null"||it.isEmpty()}?:file.getString("id").take(8)
            row.addView(text(icon(name)+" "+name,18f))
            val date=if(!file.isNull("uploaded_at"))DateFormat.getDateTimeInstance(DateFormat.SHORT,DateFormat.SHORT).format(Date(file.getLong("uploaded_at")*1000)) else "—"
            row.addView(text(bytes(if(!file.isNull("original_bytes"))file.getLong("original_bytes") else file.getLong("bytes"))+" · "+date,13f))
            row.addView(button(tr("Действия")){fileActions(file,versions,files!!)})
            add(row)
        }
        scroll.post{scroll.scrollTo(0,position)}
    }
    private fun unlock(){
        val endpoints=runCatching{session.store.route(session.server)}.getOrElse{session.message=it.message.orEmpty();render();return}
        AlertDialog.Builder(this).setTitle(tr("Ключи SSH")).setItems(endpoints.map{it.profile.name}.toTypedArray()){_,n->
            KeyUnlockDialog.show(this,this,SettingsStore(this,endpoints[n].profile.id))
        }.show()
    }
    private fun edit(change:JSONObject){session.run(tr("Сохраняем изменения…"),JSONObject().put("op","edit").put("edit",JSONObject().put("revision",session.page!!.getJSONObject("revision")).put("change",change)))}
    private fun nameDialog(title:String,value:String="",done:(String)->Unit){
        val input=EditText(this).apply{setSingleLine(true);setText(value)}
        AlertDialog.Builder(this).setTitle(title).setView(input).setNegativeButton(tr("Отмена"),null).setPositiveButton(tr("Сохранить")){_,_->done(input.text.toString())}.show()
    }
    private fun confirm(title:String,detail:String,done:()->Unit){AlertDialog.Builder(this).setTitle(title).setMessage(detail).setNegativeButton(tr("Отмена"),null).setPositiveButton(tr("Продолжить")){_,_->done()}.show()}
    private fun move(done:(String?)->Unit){
        val folders=session.page!!.getJSONObject("folders")
        val ids=listOf<String?>(null)+folders.keys().asSequence().toList()
        AlertDialog.Builder(this).setTitle(tr("Переместить")).setItems(ids.map{if(it==null)tr("Мои файлы")else folders.getJSONObject(it).getString("name")}.toTypedArray()){_,n->done(ids[n])}.show()
    }
    private fun folderActions(id:String,item:JSONObject){
        AlertDialog.Builder(this).setTitle(item.getString("name")).setItems(arrayOf(tr("Переименовать"),tr("Переместить"),tr("Удалить"))){_,n->
            when(n){
                0->nameDialog(tr("Переименовать"),item.getString("name")){edit(JSONObject().put("op","rename_folder").put("id",id).put("name",it))}
                1->move{edit(JSONObject().put("op","move_folder").put("id",id).put("parent",it?:JSONObject.NULL))}
                2->confirm(tr("Удалить папку?"),tr("Удалить можно только пустую папку.")){edit(JSONObject().put("op","remove_folder").put("id",id))}
            }
        }.show()
    }
    private fun fileActions(file:JSONObject,versions:JSONObject,files:org.json.JSONArray){
        if(file.optBoolean("metadata_unreadable")||file.isNull("expected")){session.message=tr("Не удалось расшифровать файл. Проверьте ключ и целостность данных.");render();return}
        val id=file.getString("id");val name=file.optString("name").takeUnless{it=="null"}?:id
        if(session.trash){AlertDialog.Builder(this).setTitle(name).setItems(arrayOf(tr("Восстановить"),tr("Удалить навсегда"))){_,n->
            if(n==0)edit(JSONObject().put("op","restore").put("ids",org.json.JSONArray(listOf(id))))
            else confirm(tr("Удалить навсегда"),tr("Восстановить файл будет невозможно.")){
                session.run(tr("Удаляем файл…"),JSONObject().put("op","purge").put("id",id).put("revision",session.page!!.getJSONObject("revision")))
            }
        }.show();return}
        AlertDialog.Builder(this).setTitle(name).setItems(arrayOf(tr("Сохранить"),tr("Переименовать"),tr("Переместить"),tr("Загрузить новую версию"),tr("Версии"),tr("В корзину"))){_,n->
            when(n){
                0->save(file)
                1->nameDialog(tr("Переименовать"),name){edit(JSONObject().put("op","rename_file").put("id",id).put("name",it))}
                2->move{edit(JSONObject().put("op","move_files").put("ids",org.json.JSONArray(listOf(id))).put("parent",it?:JSONObject.NULL))}
                3->{versionTarget=id;pick(true)}
                4->{
                    val ids=versions.optJSONArray(id)
                    if(ids==null||ids.length()==0){Toast.makeText(this,tr("Нет предыдущих версий"),Toast.LENGTH_SHORT).show();return@setItems}
                    val previous=(0 until ids.length()).mapNotNull{v->(0 until files.length()).map{files.getJSONObject(it)}.firstOrNull{it.optString("id")==ids.getString(v)}}
                    AlertDialog.Builder(this).setTitle(tr("Версии")).setItems(previous.map{bytes(it.optLong("bytes"))+" · "+it.optLong("uploaded_at")}.toTypedArray()){_,v->
                        AlertDialog.Builder(this).setTitle(tr("Версия файла")).setItems(arrayOf(tr("Сохранить"),tr("Восстановить"))){_,action->
                            if(action==0)save(previous[v])else edit(JSONObject().put("op","restore_version").put("id",id).put("version",previous[v].getString("id")))
                        }.show()
                    }.show()
                }
                5->confirm(tr("В корзину"),name){edit(JSONObject().put("op","trash").put("ids",org.json.JSONArray(listOf(id))))}
            }
        }.show()
    }
    private fun save(file:JSONObject){
        val target=File.createTempFile("drive-save-",".tmp",cacheDir).apply{delete()}
        val name=file.optString("name").takeUnless{it.isEmpty()||it=="null"}?:"file"
        session.run(tr("Получаем и расшифровываем файл…"),JSONObject().put("op","save").put("id",file.getString("id")).put("expected",file.getJSONObject("expected")).put("destination",target.path),export=target to name)
    }
    private fun password(export:Boolean){
        val input=EditText(this).apply{inputType=InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD;isSaveEnabled=false;hint=tr("Пароль резервной копии")}
        AlertDialog.Builder(this).setTitle(if(export)tr("Резервная копия ключа")else tr("Восстановить ключ")).setView(input)
            .setNegativeButton(tr("Отмена"),null).setPositiveButton(tr("Продолжить")){_,_->
                val phrase=input.text.toString();input.text.clear()
                if(phrase.length<12){session.message=tr("Введите пароль резервной копии длиной не менее 12 символов.");render()}
                else if(export){
                    val target=File.createTempFile("drive-key-",".age",cacheDir).apply{delete()}
                    session.run(tr("Сохраняем резервную копию…"),JSONObject().put("op","export").put("passphrase",phrase).put("destination",target.path),export=target to "secret-tunnel-files-key.age")
                }else{backupPhrase=phrase;pick(false)}
            }.show()
    }
    private fun pick(upload:Boolean){pickerUpload=upload;startActivityForResult(Intent(Intent.ACTION_OPEN_DOCUMENT).apply{type="*/*";addCategory(Intent.CATEGORY_OPENABLE);putExtra(Intent.EXTRA_ALLOW_MULTIPLE,upload&&versionTarget==null)},11)}
    private fun offerExport(){
        val file=session.readyExport?:return
        session.readyExport=null;session.waitingExport=file
        startActivityForResult(Intent(Intent.ACTION_CREATE_DOCUMENT).apply{type="application/octet-stream";addCategory(Intent.CATEGORY_OPENABLE);putExtra(Intent.EXTRA_TITLE,file.second)},12)
    }
    @Deprecated("Platform document picker compatibility")
    override fun onActivityResult(request:Int,result:Int,data:Intent?){
        super.onActivityResult(request,result,data)
        if(request==12){
            val export=session.waitingExport?:return;session.waitingExport=null
            if(result!=Activity.RESULT_OK){export.first.delete();return}
            val uri=data?.data?:run{export.first.delete();return}
            Thread{
                val error=runCatching{contentResolver.openOutputStream(uri,"wt").use{out->checkNotNull(out);export.first.inputStream().use{it.copyTo(out)}}}.exceptionOrNull()
                export.first.delete()
                main.post{session.message=if(error==null)tr("Файл сохранён.")else tr("Не удалось сохранить файл.");render()}
            }.start();return
        }
        if(request==13&&result==Activity.RESULT_OK){data?.data?.let{enqueueDocuments(listOf(it),true)};return}
        if(request!=11)return
        if(result!=Activity.RESULT_OK){backupPhrase="";return}
        val selected=(0 until (data?.clipData?.itemCount?:0)).mapNotNull{data?.clipData?.getItemAt(it)?.uri}.ifEmpty{listOfNotNull(data?.data)}
        if(selected.isEmpty())return
        if(pickerUpload&&versionTarget==null){enqueueDocuments(selected,false);return}
        val uri=selected.first()
        val upload=pickerUpload
        val phrase=backupPhrase;backupPhrase=""
        var name="file";var length=-1L
        contentResolver.query(uri,arrayOf(OpenableColumns.DISPLAY_NAME,OpenableColumns.SIZE),null,null,null)?.use{c->if(c.moveToFirst()){name=c.getString(0)?:"file";if(!c.isNull(1))length=c.getLong(1)}}
        val staging=File.createTempFile("drive-input-",".tmp",cacheDir)
        val max=if(upload)session.page?.optJSONObject("capacity")?.optLong("available_bytes")?: (512L*1024*1024) else 16384L
        val requestJson=if(upload)JSONObject().put("op","upload").put("source",staging.path).put("name",name)
            .put("folder",session.folder?:JSONObject.NULL).put("version",versionTarget?:JSONObject.NULL).put("revision",session.page!!.getJSONObject("revision"))
            else JSONObject().put("op","import").put("source",staging.path).put("passphrase",phrase)
        val resolver=applicationContext.contentResolver
        session.run(tr("Отправка в Drive…"),requestJson,input={
            check(length<0||length<=max){tr("На сервере недостаточно квоты для загрузки.")}
            check(length<0||length*3<cacheDir.usableSpace){tr("На устройстве недостаточно свободного места.")}
            try{
                resolver.openInputStream(uri).use{input->
                    checkNotNull(input);staging.outputStream().use{out->
                        val buffer=ByteArray(65536);var count=0L
                        while(true){check(!session.cancelled.get()){tr("Передача остановлена")};val n=input.read(buffer);if(n<0)break;count+=n;check(count<=max){tr("Файл превышает доступный лимит.")};out.write(buffer,0,n)}
                    }
                }
            }catch(e:Exception){staging.delete();throw e}
        })
        // The native worker owns its own encrypted spool. Delete input after it returns.
        fun cleanup(){if(session.busy)main.postDelayed({cleanup()},500)else staging.delete()}
        main.postDelayed({cleanup()},500)
    }

    private fun enqueueDocuments(uris:List<Uri>,tree:Boolean){
        val resolver=applicationContext.contentResolver
        val root=session.inputDirectory().apply{mkdirs()}
        val staging=File(root,java.util.UUID.randomUUID().toString()).apply{mkdirs()}
        val max=session.page?.optJSONObject("capacity")?.optLong("available_bytes")
            ?: ((session.page?.optLong("limit_bytes")?:0)-(session.page?.optLong("reserved_bytes")?:0)).coerceAtLeast(0)
        val localSpace=staging.usableSpace
        val request=JSONObject().put("op","enqueue").put("folder",session.folder?:JSONObject.NULL)
        session.run(tr("Подготавливаем очередь…"),request,input={
            var bytes=0L;var count=0
            fun checkedName(name:String):String{
                check(name.isNotEmpty()&&name.length<=120&&name!="."&&name!=".."&&name.none{it<' '||it in "/\\:<>\"|?*"}){tr("Имя файла содержит недопустимые знаки.")}
                return name
            }
            fun copy(uri:Uri,destination:File,depth:Int){
                check(depth<=32&&++count<=8192){tr("Слишком много файлов или вложенных папок. Разделите загрузку.")}
                check(!session.cancelled.get()){tr("Передача остановлена")}
                val projection=arrayOf(android.provider.DocumentsContract.Document.COLUMN_DISPLAY_NAME,android.provider.DocumentsContract.Document.COLUMN_MIME_TYPE)
                var name="file";var mime="application/octet-stream"
                resolver.query(uri,projection,null,null,null)?.use{c->check(c.moveToFirst());name=c.getString(0);mime=c.getString(1)}
                val target=File(destination,checkedName(name))
                if(mime==android.provider.DocumentsContract.Document.MIME_TYPE_DIR){
                    check(target.mkdir()){tr("Не удалось создать временную папку.")}
                    val children=android.provider.DocumentsContract.buildChildDocumentsUriUsingTree(uri,android.provider.DocumentsContract.getDocumentId(uri))
                    resolver.query(children,arrayOf(android.provider.DocumentsContract.Document.COLUMN_DOCUMENT_ID),null,null,null)?.use{c->
                        while(c.moveToNext())copy(android.provider.DocumentsContract.buildDocumentUriUsingTree(uri,c.getString(0)),target,depth+1)
                    }
                }else{
                    resolver.openInputStream(uri).use{input->
                        checkNotNull(input);target.outputStream().use{output->
                            val buffer=ByteArray(65536)
                            while(true){check(!session.cancelled.get()){tr("Передача остановлена")};val n=input.read(buffer);if(n<0)break
                                bytes+=n;check(bytes<=max){tr("На сервере недостаточно квоты для загрузки.")};check(bytes*3<localSpace){tr("На устройстве недостаточно свободного места.")};output.write(buffer,0,n)
                            }
                        }
                    }
                }
            }
            val sources=org.json.JSONArray()
            try{
                for(uri in uris){
                    val destination=File(staging,java.util.UUID.randomUUID().toString()).apply{mkdirs()}
                    val document=if(tree)android.provider.DocumentsContract.buildDocumentUriUsingTree(uri,android.provider.DocumentsContract.getTreeDocumentId(uri))else uri
                    copy(document,destination,0)
                    destination.listFiles()?.singleOrNull()?.let{sources.put(it.absolutePath)}?:error(tr("Выберите файлы или папку."))
                }
                request.put("sources",sources)
            }catch(error:Exception){staging.deleteRecursively();throw error}
        })
    }
    private fun bytes(value:Long):String=android.text.format.Formatter.formatShortFileSize(this,value)
    private fun nullable(value:JSONObject?,name:String):String?=value?.takeUnless{it.isNull(name)}?.optString(name)
    private fun icon(name:String)=when(name.substringAfterLast('.',"").lowercase()){
        "jpg","jpeg","png","gif","webp","heic"->"🖼";"mp4","mkv","mov","webm"->"🎬";"mp3","ogg","wav","flac"->"♫";"zip","rar","7z","gz"->"📦";"pdf"->"📕";else->"📄"
    }
}
