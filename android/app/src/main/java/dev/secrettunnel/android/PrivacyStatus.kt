package dev.secrettunnel.android

import org.json.JSONObject

/** Values are session observations. Saved profile preferences never certify a live path. */
internal object PrivacyStatus {
    data class Row(val id:String,val title:String,val value:String,val detail:String,val caution:Boolean=false)
    data class Snapshot(val fresh:Boolean,val connected:Boolean,val checking:Boolean,val rows:List<Row>)
    fun snapshot(status:JSONObject,sampleAge:Long,phase:String,interception:Boolean,protectedCount:Int,now:Long,rate:TrafficMeter.Rate,sessionAge:Long?):Snapshot {
        val fresh=sampleAge in 0..10_000
        val connected=fresh&&phase=="Работает"&&status.optBoolean("running")
        val checks=if(connected)status.optJSONObject("checks") else null
        val checking=checks?.optBoolean("running")==true
        val report=checks?.optJSONObject("report")
        val probeAge=currentProbeAge(report,now,sessionAge) ?: Long.MAX_VALUE
        val current=probeAge != Long.MAX_VALUE
        val security=if(connected)status.optJSONObject("ssh_security") else null
        val hops=security?.optJSONArray("hops")
        val route=hops?.let{array->(0 until array.length()).joinToString(" → "){array.getJSONObject(it).optString("name")}}.orEmpty()
        val rows=mutableListOf<Row>()
        rows+=Row("ssh",tr("Туннель SSH"),if(!fresh)tr("Нет свежих данных") else if(connected)tr("Подключён") else tr("Не подключён"),
            if(connected)route.ifBlank{tr("Маршрут SSH не подтверждён телеметрией")} else tr("Подключите туннель, чтобы проверить действующий маршрут."))
        rows+=Row("capture",tr("Перехват приложений"),if(!fresh)tr("Нет свежих данных") else if(interception)tr("Работает") else tr("Выключен"),
            tr("Это состояние перехватчика. Передачу конкретного приложения проверяйте в наблюдаемых соединениях."))
        val dns=if(connected)status.optJSONObject("dns") else null
        rows+=Row("dns",tr("DNS текущего сеанса"),dns?.optString("resolver")?.takeIf{it.isNotBlank()}?:tr("Нет данных в этом сеансе"),
            if(dns==null)tr("Настройка DNS сама по себе не подтверждает путь запроса.") else if(dns.optString("domains")=="selected")tr("Домены SOCKS и захваченный DNS используют выбранный резолвер на VPS.") else tr("Захваченный DNS использует выбранный резолвер; домены SOCKS — системный DNS выхода."))
        rows+=Row("guard",tr("При обрыве туннеля"),if(!fresh)tr("Нет свежих данных") else if(protectedCount>0)tr("Защита приложений включена · {0}",protectedCount) else tr("Строгая блокировка не подтверждена"),
            tr("Галочка приложения удерживает блокировку при восстановлении VPN. Для защиты при остановке самого VPN настройте Android Always-on и блокировку без VPN; это может ограничить остальные приложения."),fresh&&protectedCount==0)
        rows+=Row("dns-encryption",tr("Шифрование DNS"),if(dns!=null)tr("Захваченный DNS внутри SSH") else tr("Не проверено"),
            if(dns?.optJSONObject("tls")!=null)tr("DoT до {0}:{1}; сертификат проверяется по имени, обычный DNS при ошибке не включается.",dns.getJSONObject("tls").optString("server_name"),dns.getJSONObject("tls").optInt("port",853)) else tr("Агент использует обычный DNS к выбранному резолверу. Системный DNS VPS и DoH/DoT приложений имеют собственные настройки."))
        if(security?.optBoolean("bootstrap_dns")==true)rows+=Row("bootstrap",tr("До подключения SSH"),tr("DNS на устройстве"),tr("Имя первого SSH-сервера разрешается на устройстве до подключения туннеля."),true)
        for(key in listOf("tcp","udp","dns","ipv6")) {
            val result=report?.optJSONObject(key)
            val value=when {
                checking->tr("Проверяем…")
                result==null->tr("Нет проверки")
                !current->tr("Результат устарел")
                result.optString("status")=="passed"->tr("{0} мс",result.optLong("ms"))
                result.optString("status")=="failed"->tr("Ошибка проверки")
                result.optString("status")=="unverified"->tr("Не подтверждено")
                else->tr("Не поддерживается")
            }
            rows+=Row("probe-$key",if(key=="ipv6")"IPv6" else key.uppercase(java.util.Locale.ROOT),value,
                if(current&&result?.optString("status")=="failed"&&!checking)tr(result.optString("detail")) else if(current&&result!=null&&!checking)tr("Проверено {0} с назад",(probeAge/1000).coerceAtLeast(0)) else "",current&&result?.optString("status")=="failed"&&!checking)
        }
        fun algorithms(prefix:String,label:String,session:JSONObject?) {
            val routeHops=session?.optJSONArray("hops")
            if(routeHops==null||routeHops.length()==0) {rows+=Row(prefix,label,tr("Нет наблюдаемых параметров SSH"),"");return}
            for(index in 0 until routeHops.length()) {
                val hop=routeHops.getJSONObject(index);val alg=hop.optJSONObject("algorithms")
                val trust=when(hop.optString("trust")) {
                    "pinned"->tr("Ключ хоста совпал с закреплённым")
                    "known_hosts"->tr("Ключ хоста проверен по known_hosts")
                    "accepted_new"->tr("Ключ принят при первом подключении")
                    else->tr("Ключ хоста не проверен")
                }
                rows+=Row("$prefix-$index",label+" · "+hop.optString("name"),alg?.optString("cipher")?:tr("Нет наблюдаемых параметров SSH"),
                    trust+(if(alg==null)"" else "\n"+tr("Обмен ключами")+" · "+alg.optString("kex")+"\n"+tr("Алгоритм ключа хоста")+" · "+alg.optString("host_key")),hop.optString("trust") !in listOf("pinned","known_hosts"))
            }
        }
        algorithms("crypto",tr("Основной SSH"),security)
        val priority=if(connected)status.optJSONObject("priority_udp_ssh") else null
        if(priority?.optBoolean("separate")==true)algorithms("priority",tr("Отдельный SSH для UDP"),priority.optJSONObject("security"))
        else rows+=Row("priority",tr("Отдельный SSH для UDP"),if(priority!=null && priority.isNull("error"))tr("Ожидание UDP") else if(connected)tr("Основной SSH") else tr("Нет данных в этом сеансе"),
            if(priority!=null && !priority.isNull("error"))tr("Второй SSH недоступен. UDP использует основной туннель.") else "")
        val heartbeat=if(connected)status.optJSONObject("health")?.optString("heartbeat") else null
        rows+=Row("heartbeat",tr("Ответ агента"),when(heartbeat){"confirmed"->tr("Есть свежее подтверждение");"stale"->tr("Нет свежего подтверждения");else->tr("Нет данных в этом сеансе")},(if(connected&&status.optJSONObject("health")?.isNull("ack_age_ms")==false&&status.getJSONObject("health").has("ack_age_ms"))tr("Последний ответ {0} с назад",status.getJSONObject("health").optLong("ack_age_ms")/1000)+". " else "")+tr("Heartbeat проверяет ответ агента, а не доступность сайтов."),heartbeat=="stale")
        rows+=Row("speed",tr("Скорость сейчас"),if(connected)"↓ "+TrafficMeter.bytes(rate.down)+tr("/с")+" · ↑ "+TrafficMeter.bytes(rate.up)+tr("/с") else "—",tr("Текущий трафик, без запуска теста скорости. Нулевой трафик при простое — нормальное состояние."))
        return Snapshot(fresh,connected,checking,rows)
    }
}
