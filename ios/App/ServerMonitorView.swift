import SwiftUI

@MainActor final class ServerMonitorModel:ObservableObject{
    @Published var server=Shared.selectedProfile?.id ?? Shared.profiles.first?.id ?? ""
    @Published var snapshot:[String:Any]?
    @Published var busy=false
    @Published var error=""
    @Published var received=Date.distantPast
    private var request:String?
    func cancel(){
        guard let token=request else{return}
        request=nil;busy=false
        Task.detached { _ = try? ServerApi.cancel(token) }
    }
    func refresh(includeUpdates:Bool=false){
        guard !busy,let selected=Shared.profiles.first(where:{$0.id==server}) else{return}
        let config:String
        do{config=try selected.settings.rustConfig(keyPath:Shared.keyURL(for:selected).path)}
        catch{self.error=error.localizedDescription;snapshot=nil;return}
        let id=server;busy=true;error=""
        let token=UUID().uuidString.replacingOccurrences(of:"-",with:"")
        request=token
        Task {
            guard request==token else{return}
            var value=await Task.detached(priority:.userInitiated){ ()->[String:Any] in
                do {
                    let sample=try ServerApi.inspect(config,id:token,updates:includeUpdates)
                    return jsonObject(String(decoding:try CoreWire.encoder.encode(sample),as:UTF8.self))
                } catch {return ["error":error.localizedDescription]}
            }.value
            guard request==token else{return}
            request=nil
            if server==id {
                if let failure=value["error"] as? String {error=tr(failure);snapshot=nil}
                else{
                    if (value["updates"] as? [String:Any])?["status"] as? String=="not_requested",let previous=snapshot?["updates"]{value["updates"]=previous}
                    snapshot=value;received=Date()
                }
            }
            busy=false
        }
    }
}

struct ServerMonitorView:View {
    let palette:MobilePalette
    @StateObject private var model=ServerMonitorModel()
    private func bytes(_ s:[String:Any],_ key:String)->String{
        guard let n=s[key] as? NSNumber else{return tr("Нет данных")}
        return ByteCountFormatter.string(fromByteCount:n.int64Value,countStyle:.file)
    }
    private func state(_ value:Any?)->String{
        switch value as? String{
        case "active":return tr("Работает")
        case "inactive":return tr("Остановлена")
        case "failed":return tr("Ошибка службы")
        case "not_installed":return tr("Не установлена")
        case "activating":return tr("Запускается")
        case "deactivating":return tr("Останавливается")
        default:return tr("Проверка недоступна")
        }
    }
    private func metric(_ label:String,_ value:String)->some View {
        VStack(alignment:.leading,spacing:8){
            Text(label).font(.subheadline).foregroundColor(palette.muted)
            Text(value).font(.title2.weight(.semibold)).monospacedDigit()
        }.frame(maxWidth:.infinity,alignment:.leading).padding(16).background(palette.surface).cornerRadius(18)
    }
    var body:some View {
        VStack(alignment:.leading,spacing:16){
            MobileGroup(palette: palette) {
                HStack {
                    Label(tr("Сервер"), systemImage: "server.rack").font(.headline)
                    Spacer()
                    Picker(tr("Сервер"),selection:$model.server){ForEach(Shared.profiles){p in Text(p.name).tag(p.id)}}
                        .frame(minHeight: 44).disabled(model.busy)
                }.padding(.horizontal, 14).padding(.vertical, 6)
            }
            Button{model.refresh()}label:{Text(model.busy ? tr("Получаем состояние…"):tr("Обновить состояние")).frame(maxWidth:.infinity,minHeight:24)}
                .buttonStyle(MobileButtonStyle(palette:palette,primary:true)).disabled(model.busy||model.server.isEmpty)
            Text(tr("Только чтение. Не меняем настройки, не используем sudo и не обновляем пакеты.")).font(.footnote).foregroundColor(palette.muted)
            if model.busy{ProgressView()}
            if !model.error.isEmpty {
                Text(model.error).textSelection(.enabled)
                if let profile=Shared.profiles.first(where:{$0.id==model.server}){SSHRouteKeysView(settings:profile.settings)}
            }
            if let s=model.snapshot {
                TimelineView(.periodic(from:Date(),by:15)){context in
                    let age=max(0,Int(context.date.timeIntervalSince(model.received)))
                    VStack(alignment:.leading,spacing:8){
                        Text(age>75 ? tr("Снимок устарел"):tr("Снимок получен")).font(.headline)
                        Text(tr("Получен {0} с назад",age)).font(.caption)
                    }
                }
                if let os=s["os"] as? String{Text(os).font(.subheadline)}
                metric(tr("Загрузка CPU"),(s["cpu_percent"] as? NSNumber).map{String(format:"%.1f%%",$0.doubleValue)} ?? tr("Нет данных"))
                metric(tr("Свободная память"),bytes(s,"memory_available")+" / "+bytes(s,"memory_total"))
                ForEach(Array((s["disks"] as? [[String:Any]] ?? []).enumerated()),id:\.offset){_,disk in
                    metric(disk["scope"] as? String=="root" ? tr("Свободно на системном диске"):tr("Свободно в домашнем каталоге"),bytes(disk,"free_bytes")+" / "+bytes(disk,"total_bytes"))
                }
                metric(tr("Сеть сервера сейчас"),"↓ "+bytes(s,"rx_bytes_per_second")+"/"+tr("с")+" · ↑ "+bytes(s,"tx_bytes_per_second")+"/"+tr("с"))
                Text(tr("Службы сервера")).font(.headline)
                Text("SSH · "+state(s["ssh"])+"\nfail2ban · "+state(s["fail2ban"]))
                Text((s["agent_version"] as? String).map{tr("Агент {0}",$0)} ?? tr("Версия агента недоступна"))
                Text(tr("Блокировки в jail sshd")+" · "+((s["banned"] as? NSNumber).map{$0.stringValue} ?? tr("Счётчик недоступен")))
                Text(tr("Работающая служба не подтверждает безопасность её настроек. Счётчик fail2ban может требовать дополнительных прав.")).font(.footnote).foregroundColor(palette.muted)
                Text(tr("Обновления из кэша VPS")).font(.headline)
                Button(tr("Проверить локальный кэш обновлений")){model.refresh(includeUpdates:true)}
                    .frame(minHeight:48).disabled(model.busy)
                Text(tr("Эта проверка тяжелее сбора ресурсов и запускается только вручную. Индекс из сети не обновляется.")).font(.footnote).foregroundColor(palette.muted)
                if let updates=s["updates"] as? [String:Any],updates["status"] as? String=="cached" {
                    Text(tr("Доступно пакетов: {0} · С пометкой security: {1}",updates["available"] as? Int ?? 0,updates["security"] as? Int ?? 0))
                    if let stamp=updates["cache_at"] as? NSNumber {Text(tr("Самый старый индекс: {0}",Date(timeIntervalSince1970:stamp.doubleValue).formatted())).font(.caption)}
                }else{Text((s["updates"] as? [String:Any])?["status"] as? String=="not_requested" ? tr("Кэш обновлений ещё не проверялся."):tr("Кэш обновлений недоступен. Поддерживается локальный индекс APT."))}
                if let stamp=(s["updates"] as? [String:Any])?["checked_at"] as? NSNumber{Text(tr("Проверка кэша: {0}",Date(timeIntervalSince1970:stamp.doubleValue).formatted())).font(.caption)}
                Text(tr("Возраст кэша надо учитывать. Ноль пакетов не подтверждает отсутствие уязвимостей.")).font(.footnote).foregroundColor(palette.muted)
                DisclosureGroup(tr("Подробности измерения")){
                    VStack(alignment:.leading,spacing:12){
                        Text(tr("Запрос через SSH: {0} мс",s["request_ms"] as? Int ?? 0))
                        Text(tr("Время запроса включает SSH-вход и сбор счётчиков, это не ping."))
                        Text(tr("Счётчики относятся к ресурсам, видимым серверу. Лимиты контейнера могут отличаться."))
                        Text(tr("Сеть — сумма интерфейсов без loopback, не тест пропускной способности. Виртуальные интерфейсы могут учитывать один поток повторно."))
                    }.font(.footnote)
                }
            }else if !model.busy && model.error.isEmpty{Text(tr("Выберите сервер и обновите состояние. Активный туннель не требуется."))}
        }.foregroundColor(palette.text)
        .onDisappear{model.cancel()}
        .onChange(of:model.server){_ in model.cancel();model.snapshot=nil;model.error=""}
    }
}

