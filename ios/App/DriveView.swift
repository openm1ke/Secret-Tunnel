import SwiftUI
import UniformTypeIdentifiers
import UIKit
import CryptoKit

@MainActor final class DriveModel: ObservableObject {
    static let shared = DriveModel()
    private var recovery:DriveRecoveryStore {DriveRecoveryStore(root:root)}
    private var backgroundID:UIBackgroundTaskIdentifier = .invalid
    private var backgroundCompletion:((Bool)->Void)?
    private var execution:Task<Void,Never>?
    private var suspended=false
    private var network=DriveNetwork()
    private var transferring=false
    @Published var server = Shared.selectedProfile?.id ?? Shared.profiles.first?.id ?? ""
    @Published var page: [String:Any]?
    @Published var busy = false
    @Published var message = ""
    @Published var folder: String?
    @Published var trash = false
    @Published var exportURL: URL?
    @Published var progress = ""
    private let root: URL = {
        let path = Shared.container.appendingPathComponent("drive-v1", isDirectory:true)
        try? FileManager.default.createDirectory(at:path,withIntermediateDirectories:true,attributes:[.posixPermissions:0o700])
        var excluded=path; var values=URLResourceValues();values.isExcludedFromBackup=true;try? excluded.setResourceValues(values)
        return path
    }()
    private var ticker: Task<Void,Never>?
    var preparing: Task<[URL],Error>?
    private var stopRequested=false
    func run(_ request:[String:Any], label:String, after:URL?=nil, cleanup:URL?=nil) {
        guard !busy,let selected=Shared.profiles.first(where:{$0.id==server}) else {return}
        let config: String
        let json: String
        do {
            config=try selected.settings.rustConfig(keyPath:Shared.keyURL(for:selected).path)
            json=String(decoding:try JSONSerialization.data(withJSONObject:request),as:UTF8.self)
        } catch {message=error.localizedDescription;return}
        stopRequested=false;suspended=false;busy=true;message=label;progress=""
        let root=root.path
        let inputID=Self.inputID(server)
        ticker=Task {while !Task.isCancelled {
            try? await Task.sleep(nanoseconds:750_000_000)
            let p=jsonObject(RustCore.driveProgress(cancel:stopRequested))
            let total=(p["total"] as? NSNumber)?.int64Value ?? 0
            if total>0 {progress=tr("Передано {0} из {1}",Self.bytes((p["done"] as? NSNumber)?.int64Value ?? 0),Self.bytes(total))}
            if let queue=p["queue"] as? [String:Any] {
                progress=tr("Завершено {0} из {1}",queue["completed"] as? Int ?? 0,queue["count"] as? Int ?? 0)+"\n"+(queue["name"] as? String ?? "")+"\n"+progress
            }
        }}
        transferring=["enqueue","run_queue","enqueue_downloads","run_downloads"].contains(request["op"] as? String ?? "")
        if transferring && UIApplication.shared.applicationState == .active {
            backgroundID=UIApplication.shared.beginBackgroundTask(withName:"Drive") { [weak self] in
                Task { @MainActor in self?.suspendForSystem() }
            }
        }
        execution=Task {
            let raw:String
            if transferring {
                do {
                    try recovery.begin(server:server,request:request)
                    raw=await transfer(config:config,root:root)
                } catch {raw="{\"error\":\"Could not save Drive recovery state\"}"}
            } else { raw=await Task.detached(priority:.userInitiated){RustCore.drive(config,request:json,root:root)}.value }
            if let cleanup {try? FileManager.default.removeItem(at:cleanup)}
            let result=jsonObject(raw)
            if result["error"]==nil && (request["op"] as? String=="discard" || (request["op"] as? String=="discard_downloads" && (recovery.read()?.request["op"] as? String ?? "").contains("downloads"))) {try? recovery.clear()}
            if let error=result["error"] as? String {
                if request["op"] as? String == "page" {page=nil}
                message=tr(error)
                if ["enqueue","run_queue","discard","enqueue_downloads","run_downloads"].contains(request["op"] as? String ?? "") {
                    let recovered=await Task.detached(priority:.userInitiated){jsonObject(RustCore.drive(config,request:"{\"op\":\"page\"}",root:root))}.value
                    if recovered["error"]==nil {page=recovered}
                }
                if let after {try? FileManager.default.removeItem(at:after)}
            } else if let after {exportURL=after;message=tr("Файл готов к сохранению.")}
            else if request["op"] as? String == "page" {page=result;message=""}
            else {
                let latest=await Task.detached(priority:.userInitiated){jsonObject(RustCore.drive(config,request:"{\"op\":\"page\"}",root:root))}.value
                if let error=latest["error"] as? String {page=nil;message=tr(error)}
                else {page=latest;message=tr(stopRequested ? "Передача остановлена":"Готово")}
            }
            if let page, page["queue"] is NSNull, recovery.read()==nil {try? FileManager.default.removeItem(at:URL(fileURLWithPath:root).appendingPathComponent("imports/"+inputID))}
            ticker?.cancel();ticker=nil;busy=false;transferring=false;execution=nil
            if backgroundID != .invalid {UIApplication.shared.endBackgroundTask(backgroundID);backgroundID = .invalid}
            backgroundCompletion?(result["error"]==nil);backgroundCompletion=nil
            if recovery.read()?.enabled==true {DriveBackground.schedule()}
        }
    }
    func refresh(){run(["op":"page"],label:tr("Читаем каталог…"))}
    func edit(_ change:[String:Any]){
        guard let revision=page?["revision"] as? [String:Any] else{return}
        run(["op":"edit","edit":["revision":revision,"change":change]],label:tr("Сохраняем изменения…"))
    }
    func cancel(){try? recovery.pause();stopRequested=true;preparing?.cancel();_=RustCore.driveProgress(cancel:true)}
    func suspendForSystem() {
        guard transferring else{return}
        suspended=true;stopRequested=true;_=RustCore.driveProgress(cancel:true)
        if backgroundID != .invalid {UIApplication.shared.endBackgroundTask(backgroundID);backgroundID = .invalid}
        DriveBackground.schedule()
    }
    var hasRecovery:Bool {recovery.read() != nil}
    var automaticRecovery:Bool {recovery.read()?.enabled==true}
    func recover(manual:Bool=false) {
        guard !busy,let job=recovery.read(),job.enabled || manual else{return}
        server=job.server;suspended=false
        run(job.request,label:tr("Восстанавливаем очередь…"))
    }
    func handleBackground(_ completion:@escaping(Bool)->Void) {
        guard !busy else {completion(false);return}
        backgroundCompletion=completion;recover()
        if !busy {backgroundCompletion=nil;completion(false)}
    }
    private func transfer(config:String,root:String) async -> String {
        func call(_ request:[String:Any]) async -> [String:Any] {
            guard !stopRequested else{return ["error":tr("Передача остановлена")]}
            guard let data=try? JSONSerialization.data(withJSONObject:request) else{return ["error":"Invalid Drive request"]}
            let json=String(decoding:data,as:UTF8.self)
            return await Task.detached(priority:.utility){jsonObject(RustCore.drive(config,request:json,root:root))}.value
        }
        var last:[String:Any]=["error":tr("Передача остановлена")]
        for attempt in 0..<4 {
            if stopRequested {break}
            if attempt>0 {
                message=tr("Связь прервана. Повтор {0} из {1}",attempt,3)
                while !network.available && !stopRequested {
                    message=tr("Ожидаем сеть. Очередь сохранена.")
                    try? await Task.sleep(nanoseconds:1_000_000_000)
                }
                try? await Task.sleep(nanoseconds:UInt64(2 << (attempt-1))*1_000_000_000)
                if stopRequested {break}
            }
            guard let saved=recovery.read() else{break}
            if (saved.request["op"] as? String ?? "").contains("downloads") {
                if saved.request["op"] as? String == "enqueue_downloads" {
                    last=await call(saved.request)
                    if last["error"] != nil {continue}
                    if stopRequested {break}
                    do {try recovery.running(server:server,downloads:true)}catch{last=["error":"Could not save Drive recovery state"];break}
                }
                last=await call(["op":"run_downloads"])
                if last["error"]==nil {do{try recovery.clear()}catch{last=["error":"Could not save Drive recovery state"]};break}
                continue
            }
            let local=await call(["op":"local_queue"])
            if local["error"] != nil {last=local;continue}
            if saved.request["op"] as? String == "enqueue" {
                if local["queued"] as? Bool != true {
                    last=await call(saved.request)
                    if last["error"] != nil {continue}
                }
                if stopRequested {last=["error":tr("Передача остановлена")];break}
                do {try recovery.running(server:server)}catch{last=["error":"Could not save Drive recovery state"];break}
            }
            last=(await call(["op":"local_queue"]))
            if last["error"] != nil {continue}
            if last["queued"] as? Bool == true {last=await call(["op":"run_queue"])}
            if last["error"]==nil {do {try recovery.clear()}catch{last=["error":"Could not save Drive recovery state"]};break}
        }
        if last["error"] != nil && !suspended {try? recovery.pause()}
        return String(decoding:(try? JSONSerialization.data(withJSONObject:last)) ?? Data(),as:UTF8.self)
    }
    static func bytes(_ n:Int64)->String{ByteCountFormatter.string(fromByteCount:n,countStyle:.file)}
    static func inputID(_ id:String)->String{SHA256.hash(data:Data(id.utf8)).map{String(format:"%02x",$0)}.joined()}
    static func scratch(_ name:String)->URL{
        let dir=FileManager.default.temporaryDirectory.appendingPathComponent("drive-"+UUID().uuidString,isDirectory:true)
        try? FileManager.default.createDirectory(at:dir,withIntermediateDirectories:true,attributes:[.posixPermissions:0o700])
        return dir.appendingPathComponent(name)
    }
}

struct DriveView: View {
    let palette: MobilePalette
    @EnvironmentObject private var tunnel:TunnelController
    @StateObject private var model = DriveModel.shared
    @State private var importOpen=false
    @State private var folderPicker=false
    @State private var importingBackup=false
    @State private var exportOpen=false
    @State private var downloadPicker=false
    @State private var selectedDownloads=Set<String>()
    @State private var password=""
    @State private var importPhrase=""
    @State private var passwordOpen=false
    @State private var backupExport=false
    @State private var versionTarget:String?
    @State private var nameOpen=false
    @State private var inputName=""
    @State private var renameTarget:String?
    @State private var renameFolder=false
    @State private var confirm: String?
    @State private var deleteTarget:String?
    @State private var discardQueue=false
    @State private var moving:String?
    @State private var movingFolder=false
    @State private var history:String?
    @State private var query=""
    private var files:[[String:Any]]{model.page?["files"] as? [[String:Any]] ?? []}
    private var folders:[String:[String:Any]]{model.page?["folders"] as? [String:[String:Any]] ?? [:]}
    private var trash:[String:Any]{model.page?["trash"] as? [String:Any] ?? [:]}
    private var versions:[String:[String]]{model.page?["versions"] as? [String:[String]] ?? [:]}
    private var visible:[[String:Any]]{
        let archived=Set(versions.values.flatMap{$0})
        return files.filter{file in
            let id=file["id"] as? String ?? ""
            return !archived.contains(id) && (trash[id] != nil)==model.trash && (model.trash || (file["folder"] as? String)==model.folder)
                && (query.isEmpty || (file["name"] as? String ?? "").localizedCaseInsensitiveContains(query))
        }.sorted{($0["name"] as? String ?? "") < ($1["name"] as? String ?? "")}
    }
    var body: some View {
        VStack(alignment:.leading,spacing:14) {
            Picker(tr("Сервер"),selection:$model.server){ForEach(Shared.profiles){p in Text(p.name).tag(p.id)}}
                .disabled(model.busy)
            if model.hasRecovery && !model.busy {
                Text(tr("Очередь сохранена на устройстве."))
                action(tr("Продолжить очередь")){model.recover(manual:true)}
            }
            if Shared.profiles.isEmpty {Text(tr("Добавьте сервер в разделе «Серверы»."))}
            else {
                action(tr("Обновить список")){model.refresh()}
                if !model.message.isEmpty {Text(model.message).font(.subheadline).textSelection(.enabled).accessibilityAddTraits(.updatesFrequently)}
                if model.busy {
                    ProgressView();Text(model.progress)
                    Button(tr("Приостановить")){model.cancel()}.frame(minHeight:48)
                } else if let page=model.page {
                    contents(page)
                } else {
                    action(tr("Настроить файлы")){model.run(["op":"setup"],label:tr("Настраиваем файлы на сервере…"))}
                    Text(tr("Если агент устарел, обновите его в настройках сервера. Для Drive не нужны публичные порты.")).font(.footnote)
                    if let profile=Shared.profiles.first(where:{$0.id==model.server}) {
                        SSHRouteKeysView(settings:profile.settings)
                    }
                }
            }
        }
        .foregroundColor(palette.text)
        .onAppear{RustCore.driveTunnelActive(tunnel.isConnected);model.recover();if model.page==nil && !model.server.isEmpty {model.refresh()}}
        .onChange(of:tunnel.isConnected){RustCore.driveTunnelActive($0)}
        .onChange(of:model.server){_ in model.page=nil;model.folder=nil;model.trash=false;query="";model.refresh()}
        .onChange(of:model.exportURL){url in if url != nil {exportOpen=true}}
        .fileImporter(isPresented:$importOpen,allowedContentTypes:[.data],allowsMultipleSelection:!importingBackup&&versionTarget==nil){result in imported(result)}
        .sheet(isPresented:$downloadPicker){
            NavigationView {
                List(visible.indices,id:\.self){i in
                    let f=visible[i];let id=f["id"] as? String ?? ""
                    Button {if selectedDownloads.contains(id){selectedDownloads.remove(id)}else{selectedDownloads.insert(id)}} label:{
                        HStack{Image(systemName:selectedDownloads.contains(id) ? "checkmark.circle.fill":"circle");Text(f["name"] as? String ?? id)}
                    }
                }.navigationTitle(tr("Скачать файлы")).toolbar{
                    ToolbarItem(placement:.cancellationAction){Button(tr("Отмена")){downloadPicker=false}}
                    ToolbarItem(placement:.confirmationAction){Button(tr("Скачать")){let chosen=visible.filter{selectedDownloads.contains($0["id"] as? String ?? "")};downloadPicker=false;download(chosen)}.disabled(selectedDownloads.isEmpty)}
                }
            }
        }
        .sheet(isPresented:$folderPicker){
            DriveFolderPicker {result in folderPicker=false;imported(result)}
        }
        .sheet(isPresented:$exportOpen,onDismiss:{
            if let url=model.exportURL,!url.path.hasPrefix(Shared.container.appendingPathComponent("drive-v1").path+"/") {try? FileManager.default.removeItem(at:url.deletingLastPathComponent())}
            model.exportURL=nil
        }) {
            if let url=model.exportURL {DriveExport(url:url){exportOpen=false}}
        }
        .sheet(isPresented:$passwordOpen,onDismiss:{password=""}) {
            NavigationView{
                Form {
                    Section {
                        SecureField(tr("Пароль резервной копии"),text:$password).textContentType(.password)
                        Text(tr("Введите пароль резервной копии длиной не менее 12 символов.")).font(.footnote)
                    }
                    Button(tr("Продолжить")){
                        let phrase=password;password="";passwordOpen=false
                        if backupExport {
                            let url=DriveModel.scratch("secret-tunnel-files-key.age")
                            model.run(["op":"export","passphrase":phrase,"destination":url.path],label:tr("Сохраняем резервную копию…"),after:url)
                        }else {importPhrase=phrase;importingBackup=true;importOpen=true}
                    }.disabled(password.count<12)
                }.navigationTitle(tr("Ключ файлов")).toolbar{ToolbarItem(placement:.cancellationAction){Button(tr("Отмена")){passwordOpen=false}}}
            }
        }
        .sheet(isPresented:$nameOpen){
            NavigationView{Form {
                TextField(tr("Название"),text:$inputName)
                Button(tr("Сохранить")){
                    let name=inputName;nameOpen=false
                    if let id=renameTarget {model.edit(["op":renameFolder ? "rename_folder":"rename_file","id":id,"name":name])}
                    else {model.edit(["op":"create","name":name,"parent":model.folder as Any? ?? NSNull()])}
                }.disabled(inputName.trimmingCharacters(in:.whitespacesAndNewlines).isEmpty)
            }.navigationTitle(tr(renameTarget==nil ? "Новая папка":"Переименовать")).toolbar{ToolbarItem(placement:.cancellationAction){Button(tr("Отмена")){nameOpen=false}}}}
        }
        .sheet(isPresented:Binding(get:{moving != nil},set:{if !$0{moving=nil}})){
            NavigationView{List {
                moveChoice(nil,tr("Мои файлы"))
                ForEach(folders.keys.sorted(),id:\.self){id in moveChoice(id,folders[id]?["name"] as? String ?? id)}
            }.navigationTitle(tr("Переместить")).toolbar{ToolbarItem(placement:.cancellationAction){Button(tr("Отмена")){moving=nil}}}}
        }
        .sheet(isPresented:Binding(get:{history != nil},set:{if !$0{history=nil}})){
            NavigationView{List {
                ForEach(versions[history ?? ""] ?? [],id:\.self){id in
                    if let file=files.first(where:{$0["id"] as? String == id}) {
                        VStack(alignment:.leading){
                            Text(DriveModel.bytes((file["bytes"] as? NSNumber)?.int64Value ?? 0))
                            Text(date(file)).font(.caption)
                            Button(tr("Сохранить")){save(file)}
                            Button(tr("Восстановить")){if let current=history{model.edit(["op":"restore_version","id":current,"version":id]);history=nil}}
                        }
                    }
                }
            }.navigationTitle(tr("Версии")).toolbar{ToolbarItem(placement:.cancellationAction){Button(tr("Закрыть")){history=nil}}}}
        }
        .alert(tr(confirm ?? ""),isPresented:Binding(get:{confirm != nil},set:{if !$0{confirm=nil}})){
            Button(tr("Отмена"),role:.cancel){confirm=nil}
            Button(tr("Продолжить"),role:deleteTarget == nil ? nil : .destructive){
                if confirm=="Очистить скачивания" {model.run(["op":"discard_downloads"],label:tr("Удаляем локальные копии…"))}
                else if let id=deleteTarget,let revision=model.page?["revision"] {
                    model.run(["op":"purge","id":id,"revision":revision],label:tr("Удаляем файл…"))
                }else{model.run(["op":"bind"],label:tr("Настраиваем доступ по SSH…"))}
                confirm=nil;deleteTarget=nil
            }
        } message:{Text(tr(confirm=="Очистить скачивания" ? "Локальные копии и незавершённые скачивания будут удалены. Файлы на сервере сохранятся." : deleteTarget == nil ? "Для пустого Drive создадим ключ. Если файлы уже загружены, сначала перенесите резервную копию ключа.":"Восстановить файл будет невозможно."))}
        .confirmationDialog(tr("Удалить очередь"),isPresented:$discardQueue,titleVisibility:.visible){
            Button(tr("Удалить очередь"),role:.destructive){model.run(["op":"discard"],label:tr("Отменяем отправку…"))}
        }
    }
    @ViewBuilder private func contents(_ page:[String:Any])->some View{
        Text(tr("Занято {0} из {1}",DriveModel.bytes((page["reserved_bytes"] as? NSNumber)?.int64Value ?? 0),DriveModel.bytes((page["limit_bytes"] as? NSNumber)?.int64Value ?? 0))).font(.subheadline)
        if let cap=page["capacity"] as? [String:Any] {
            Text(tr("Доступно для загрузки · {0}",DriveModel.bytes((cap["available_bytes"] as? NSNumber)?.int64Value ?? 0))).font(.footnote)
        }
        if page["needs_key"] as? Bool == true || page["folder_error"] as? String != nil {
            Text(tr("Если у вас уже есть файлы на сервере, восстановите ключ с первого компьютера. Новый ключ их не откроет."))
            action(tr("Доступ с других устройств")){deleteTarget=nil;confirm="Включить доступ по SSH"}
            action(tr("Восстановить ключ")){backupExport=false;passwordOpen=true}
        }else{
            DisclosureGroup(tr("Ключ файлов")) {
                if let key=page["key_info"] as? [String:Any] {Text(tr("Доступ по SSH включён")+" · "+(key["fingerprint"] as? String ?? "")).font(.caption).textSelection(.enabled)}
                action(tr("Резервная копия ключа")){backupExport=true;passwordOpen=true}
            }
            Button(tr(model.trash ? "Мои файлы":"Корзина")){model.trash.toggle()}.frame(minHeight:48)
            if let queue=page["queue"] as? [String:Any] {
                Text(tr("Очередь загрузки")).font(.headline)
                Text(tr("Завершено {0} из {1}",queue["completed"] as? Int ?? 0,queue["count"] as? Int ?? 0))
                action(tr("Продолжить очередь")){model.run(["op":"run_queue"],label:tr("Отправка в Drive…"))}
                action(tr("Удалить очередь")){discardQueue=true}
                DisclosureGroup(tr("Файлы в очереди · {0}",queue["count"] as? Int ?? 0)){
                    let entries=queue["entries"] as? [[String:Any]] ?? []
                    ForEach(entries.indices,id:\.self){i in Text(entries[i]["name"] as? String ?? "").font(.caption)}
                }
            }
            if page["pending"] as? [String:Any] != nil && page["queue"] is NSNull {
                Text(tr("Есть приостановленная отправка."))
                action(tr("Продолжить")){model.run(["op":"resume"],label:tr("Отправка в Drive…"))}
                action(tr("Отменить отправку")){model.run(["op":"discard"],label:tr("Отменяем отправку…"))}
            }
            if !model.trash{
                Text(model.folder.flatMap{folders[$0]?["name"] as? String} ?? tr("Мои файлы")).font(.title2.bold())
                if let id=model.folder {action("↑ "+tr("Назад")){model.folder=folders[id]?["parent"] as? String}}
                HStack{
                    action(tr("Отправить файлы")){versionTarget=nil;importingBackup=false;importOpen=true}
                    action(tr("Загрузить папку")){versionTarget=nil;importingBackup=false;folderPicker=true}
                    Menu {
                        Button(tr("Новая папка")){renameTarget=nil;inputName="";nameOpen=true}
                    }label:{Image(systemName:"plus").frame(width:48,height:48)}
                }.disabled(page["pending"] as? [String:Any] != nil)
                ForEach(folders.keys.filter{folders[$0]?["parent"] as? String == model.folder}.sorted(),id:\.self){id in
                    HStack{
                        Button{model.folder=id}label:{Label(folders[id]?["name"] as? String ?? id,systemImage:"folder.fill").frame(maxWidth:.infinity,minHeight:48,alignment:.leading).contentShape(Rectangle())}
                        Spacer()
                        Menu {
                            Button(tr("Переименовать")){renameTarget=id;renameFolder=true;inputName=folders[id]?["name"] as? String ?? "";nameOpen=true}
                            Button(tr("Переместить")){moving=id;movingFolder=true}
                            Button(tr("Удалить")){model.edit(["op":"remove_folder","id":id])}
                        }label:{Image(systemName:"ellipsis.circle").frame(width:48,height:48)}
                    }
                }
            }
            downloads(page)
            if !model.trash && !visible.isEmpty {action(tr("Скачать файлы")){selectedDownloads=[];downloadPicker=true}}
            TextField(tr("Поиск по имени"),text:$query).textFieldStyle(.roundedBorder)
            if visible.isEmpty {Text(tr("Файлов пока нет.")).foregroundColor(palette.muted)}
            ForEach(visible.indices,id:\.self){index in
                let file=visible[index]
                let id=file["id"] as? String ?? ""
                HStack(alignment:.top){
                    Image(systemName:icon(file)).font(.title2).foregroundColor(palette.accent).frame(width:32)
                    VStack(alignment:.leading,spacing:4){
                        Text(file["name"] as? String ?? String(id.prefix(8))).font(.headline)
                        Text(DriveModel.bytes((file["original_bytes"] as? NSNumber ?? file["bytes"] as? NSNumber)?.int64Value ?? 0)+" · "+date(file)).font(.caption).foregroundColor(palette.muted)
                    }
                    Spacer()
                    Menu {
                        if model.trash {
                            Button(tr("Восстановить")){model.edit(["op":"restore","ids":[id]])}
                            Button(tr("Удалить навсегда"),role:.destructive){deleteTarget=id;confirm="Удалить навсегда"}
                        }else{
                            Button(tr("Сохранить")){save(file)}
                            Button(tr("Переименовать")){renameTarget=id;renameFolder=false;inputName=file["name"] as? String ?? "";nameOpen=true}
                            Button(tr("Переместить")){moving=id;movingFolder=false}
                            Button(tr("Загрузить новую версию")){versionTarget=id;importingBackup=false;importOpen=true}
                            Button(tr("Версии")){history=id}
                            Button(tr("В корзину"),role:.destructive){model.edit(["op":"trash","ids":[id]])}
                        }
                    }label:{Image(systemName:"ellipsis.circle").frame(width:48,height:48)}.accessibilityLabel(tr("Действия"))
                }.padding(14).background(palette.surface).cornerRadius(12)
            }
        }
    }
    private func action(_ label:String,_ perform:@escaping()->Void)->some View {
        Button(action:perform){Text(label).frame(maxWidth:.infinity,minHeight:24)}.buttonStyle(MobileButtonStyle(palette:palette)).disabled(model.busy)
    }
    private func moveChoice(_ folder:String?,_ label:String)->some View{
        Button(label){
            guard let id=moving else{return}
            if movingFolder {model.edit(["op":"move_folder","id":id,"parent":folder as Any? ?? NSNull()])}
            else {model.edit(["op":"move_files","ids":[id],"parent":folder as Any? ?? NSNull()])}
            moving=nil
        }.frame(minHeight:48)
    }
    private func save(_ file:[String:Any]){download([file])}
    private func download(_ files:[[String:Any]]){
        let entries=files.compactMap{f->[String:Any]? in
            guard let id=f["id"],let expected=f["expected"] else{return nil}
            return ["id":id,"expected":expected,"name":f["name"] as? String ?? "file"]
        }
        guard !entries.isEmpty else{return}
        model.run(["op":"enqueue_downloads","files":entries],label:tr("Скачиваем файлы…"))
    }
    @ViewBuilder private func downloads(_ page:[String:Any])->some View {
        if let q=page["downloads"] as? [String:Any],let rows=q["entries"] as? [[String:Any]],!rows.isEmpty {
            Text(tr("Скачивания на устройство")).font(.headline)
            Text(tr("Завершено {0} из {1}",q["completed"] as? Int ?? 0,q["count"] as? Int ?? 0))
            if (q["completed"] as? Int ?? 0)<rows.count {action(tr("Продолжить скачивание")){model.run(["op":"run_downloads"],label:tr("Скачиваем файлы…"))}}
            ForEach(rows.indices,id:\.self){i in
                let row=rows[i]
                VStack(alignment:.leading){
                    Text(row["name"] as? String ?? "")
                    if row["done"] as? Bool == true,let path=row["destination"] as? String {
                        action(tr("Сохранить копию")){model.exportURL=URL(fileURLWithPath:path)}
                    }else{Text(tr("В очереди")).font(.caption)}
                }
            }
            action(tr("Очистить скачивания")){confirm="Очистить скачивания"}
        }
    }
    private func imported(_ result:Result<[URL],Error>){
        guard case let .success(urls)=result,!urls.isEmpty else {password="";importPhrase="";return}
        let backup=importingBackup;let phrase=importPhrase;importPhrase=""
        let version=versionTarget;let folder=model.folder
        let inputID=DriveModel.inputID(model.server)
        let capacity=(model.page?["capacity"] as? [String:Any])?["available_bytes"] as? NSNumber
        let maximum=backup ? Int64(16384) : capacity?.int64Value ?? 512*1024*1024
        guard let revision=model.page?["revision"] else {return}
        model.busy=true;model.message=tr("Подготавливаем очередь…")
        Task {
            do {
                let preparation=Task.detached(priority:.userInitiated){()->[URL] in
                    let imports=Shared.container.appendingPathComponent("drive-v1/imports/"+inputID,isDirectory:true)
                    let base=imports.appendingPathComponent(UUID().uuidString,isDirectory:true)
                    try FileManager.default.createDirectory(at:base,withIntermediateDirectories:true,attributes:[.posixPermissions:0o700,.protectionKey:FileProtectionType.completeUntilFirstUserAuthentication])
                    do{
                        var total:Int64=0;var count=0;var targets:[URL]=[]
                        func validate(_ url:URL,_ depth:Int)throws {
                            try Task.checkCancellation()
                            count+=1
                            guard count<=8192,depth<=32 else {throw SetupFailure(tr("Слишком много файлов или вложенных папок. Разделите загрузку."))}
                            let attr=try url.resourceValues(forKeys:[.isDirectoryKey,.isRegularFileKey,.isSymbolicLinkKey,.fileSizeKey])
                            guard attr.isSymbolicLink != true else {throw SetupFailure(tr("Символические ссылки и специальные файлы не загружаются."))}
                            if attr.isDirectory==true {
                                for child in try FileManager.default.contentsOfDirectory(at:url,includingPropertiesForKeys:nil){try validate(child,depth+1)}
                            }else {
                                guard attr.isRegularFile==true else {throw SetupFailure(tr("Символические ссылки и специальные файлы не загружаются."))}
                                total+=Int64(attr.fileSize ?? 0)
                                guard total<=maximum else {throw SetupFailure(tr("Файл превышает доступный лимит."))}
                            }
                        }
                        for url in urls {
                            try Task.checkCancellation()
                            let allowed=url.startAccessingSecurityScopedResource()
                            defer{if allowed{url.stopAccessingSecurityScopedResource()}}
                            try validate(url,0)
                            let free=(try FileManager.default.attributesOfFileSystem(forPath:base.path)[.systemFreeSize] as? NSNumber)?.int64Value ?? 0
                            guard total*3<free else {throw SetupFailure(tr("На устройстве недостаточно свободного места."))}
                            let group=base.appendingPathComponent(UUID().uuidString,isDirectory:true)
                            try FileManager.default.createDirectory(at:group,withIntermediateDirectories:false)
                            let target=group.appendingPathComponent(url.lastPathComponent)
                            var coordinatorError:NSError?
                            var copyError:Error?
                            NSFileCoordinator().coordinate(readingItemAt:url,options:[],error:&coordinatorError){source in
                                do{try FileManager.default.copyItem(at:source,to:target)}catch{copyError=error}
                            }
                            if let error=coordinatorError ?? copyError as NSError? {throw error}
                            try Task.checkCancellation()
                            targets.append(target)
                        }
                        return targets
                    }catch{try? FileManager.default.removeItem(at:base);throw error}
                }
                model.preparing=preparation
                let paths=try await preparation.value
                if preparation.isCancelled {
                    for path in paths {try? FileManager.default.removeItem(at:path)}
                    throw CancellationError()
                }
                model.preparing=nil
                model.busy=false
                if backup {
                    model.run(["op":"import","source":paths[0].path,"passphrase":phrase],label:tr("Восстанавливаем ключ…"),cleanup:paths[0])
                }else if let version {
                    model.run(["op":"upload","source":paths[0].path,"name":paths[0].lastPathComponent,"folder":folder as Any? ?? NSNull(),"version":version,"revision":revision],label:tr("Отправка в Drive…"),cleanup:paths[0])
                }else {
                    model.run(["op":"enqueue","sources":paths.map(\.path),"folder":folder as Any? ?? NSNull()],label:tr("Отправка в Drive…"))
                }
            }catch{model.preparing=nil;model.busy=false;model.message=error.localizedDescription}
        }
    }
    private func date(_ file:[String:Any])->String{
        guard let value=file["uploaded_at"] as? NSNumber else{return "—"}
        return Date(timeIntervalSince1970:value.doubleValue).formatted(date:.abbreviated,time:.shortened)
    }
    private func icon(_ file:[String:Any])->String{
        let ext=(file["name"] as? NSString)?.pathExtension.lowercased() ?? ""
        switch ext{
        case "jpg","jpeg","png","heic","webp":return "photo"
        case "mp4","mov","mkv","webm":return "film"
        case "mp3","ogg","wav","flac":return "music.note"
        case "zip","rar","7z","gz":return "archivebox"
        case "pdf":return "doc.richtext"
        default:return "doc"
        }
    }
}
private struct DriveExport:UIViewControllerRepresentable{
    let url:URL
    let completed:()->Void
    func makeCoordinator()->Coordinator{Coordinator(completed)}
    func makeUIViewController(context:Context)->UIDocumentPickerViewController{
        let picker=UIDocumentPickerViewController(forExporting:[url],asCopy:true)
        picker.delegate=context.coordinator;return picker
    }
    func updateUIViewController(_ controller:UIDocumentPickerViewController,context:Context){}
    final class Coordinator:NSObject,UIDocumentPickerDelegate{
        let completed:()->Void
        init(_ completed:@escaping()->Void){self.completed=completed}
        func documentPicker(_ controller:UIDocumentPickerViewController,didPickDocumentsAt urls:[URL]){completed()}
        func documentPickerWasCancelled(_ controller:UIDocumentPickerViewController){completed()}
    }
}


private struct DriveFolderPicker:UIViewControllerRepresentable{
    let completed:(Result<[URL],Error>)->Void
    func makeCoordinator()->Coordinator{Coordinator(completed)}
    func makeUIViewController(context:Context)->UIDocumentPickerViewController{
        let picker=UIDocumentPickerViewController(forOpeningContentTypes:[.folder],asCopy:false)
        picker.allowsMultipleSelection=true;picker.delegate=context.coordinator;return picker
    }
    func updateUIViewController(_ controller:UIDocumentPickerViewController,context:Context){}
    final class Coordinator:NSObject,UIDocumentPickerDelegate{
        let completed:(Result<[URL],Error>)->Void
        init(_ completed:@escaping(Result<[URL],Error>)->Void){self.completed=completed}
        func documentPicker(_ controller:UIDocumentPickerViewController,didPickDocumentsAt urls:[URL]){completed(.success(urls))}
        func documentPickerWasCancelled(_ controller:UIDocumentPickerViewController){completed(.success([]))}
    }
}
