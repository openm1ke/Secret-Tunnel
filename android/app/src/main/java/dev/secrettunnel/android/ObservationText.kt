package dev.secrettunnel.android

import org.json.JSONObject
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

internal object ObservationText {
    fun source(value:String)=when(value){"socks"->tr("Движок SOCKS");"interceptor"->tr("Перехватчик");"vpn"->tr("Пакеты VPN");else->tr("Событие правила")}
    fun describe(snapshot:JSONObject,query:String=""):String=buildString {
        val needle=query.trim().lowercase()
        val events=snapshot.optJSONArray("events")
        var shown=0
        for(i in 0 until (events?.length()?:0)){
            val e=events!!.getJSONObject(i)
            val name=e.optJSONObject("name")
            val names=name?.optJSONArray("names")?.let{list->(0 until list.length()).map{list.optString(it)}}.orEmpty()
            val who=listOf("application","process").map{e.optString(it).takeUnless{value->e.isNull(it)||value.isBlank()}}.firstOrNull{it!=null}?:tr("Приложение неизвестно")
            val destination=e.optString("destination").takeUnless{e.isNull("destination")||it.isBlank()}
            if(needle.isNotBlank() && listOf(who,e.optString("protocol"),e.optString("channel"),destination.orEmpty(),names.joinToString()).none{needle in it.lowercase()})continue
            if(shown++>=50)break
            val time=SimpleDateFormat("HH:mm:ss",Locale.ROOT).format(Date(e.optLong("at_ms")))
            val target=if(e.optBoolean("destination_hidden"))tr("Назначение скрыто") else destination?:names.joinToString().ifBlank{tr("Назначение неизвестно")}
            val channel=when(e.optString("channel")){"main"->tr("Основной SSH");"priority_udp"->tr("Отдельный SSH для UDP");else->tr("SSH не подтверждён")}
            val outcome=when(e.optString("outcome")){
                "opened"->tr("Соединение открыто");"queued"->tr("Поставлено в очередь SSH");"closed"->tr("Соединение закрыто")
                "failed"->tr("Ошибка соединения");"blocked"->tr("Заблокировано");"cancelled"->tr("Наблюдение прервано");"session_ended"->tr("Сеанс завершён");else->tr("Наблюдалось")}
            append("$time · ${source(e.optString("source"))} · ${e.optString("protocol")} · $outcome\n")
            append("$who → $target"+if(e.optInt("port")>0)":${e.optInt("port")}" else "")
            val action=when(e.optString("action")){"tunnel"->tr("В туннель");"direct"->tr("Напрямую");"block"->tr("Блокировка");"captured"->tr("Захвачено VPN");else->tr("Неизвестно")}
            append("\n$action · $channel")
            if(e.optInt("proxy_port")>0)append(tr(" · вход SOCKS: {0}",e.optInt("proxy_port")))
            append("\n"+when(e.optString("identity")){"process_log"->tr("Имя процесса из перехватчика");"uid_lookup"->tr("UID проверен системой");"uid_cache"->tr("UID из кэша");else->tr("Приложение неизвестно")})
            if(!e.isNull("uid"))append(" · UID ${e.optInt("uid")}")
            val rule=e.optJSONObject("rule")
            val ruleText=when(rule?.optString("id")){"hidden"->tr("Скрыто");"vpn_allowed_apps"->tr("VPN выбранных приложений");null->tr("Неизвестно");else->"${rule.optString("id")} ${rule.optString("label")}"}
            append("\n"+tr("Правило: {0}",ruleText))
            if(name!=null)append("\n"+when(name.optString("source")){"request"->tr("Имя из SOCKS-запроса");"tls"->tr("Имя из TLS");"component_domain"->tr("Домен из события правила");else->if(name.optBoolean("ambiguous"))tr("DNS-подсказка: несколько имён") else tr("DNS-подсказка")}+" · "+names.joinToString())
            val route=e.optJSONArray("route")
            if(route!=null && route.length()>0)append("\n"+tr("Маршрут сеанса: {0}",(0 until route.length()).joinToString(" → "){route.optString(it)}))
            if(!e.isNull("requested_destination")&&e.has("requested_destination"))append("\n"+tr("Исходное назначение: {0}",e.optString("requested_destination")))
            if(!e.isNull("error")&&e.has("error"))append("\n"+e.optString("error"))
            if(!e.isNull("failure_stage")&&e.has("failure_stage"))append("\n"+if(e.optString("failure_stage")=="open")tr("Ошибка до открытия соединения") else tr("Ошибка при передаче"))
            append("\n\n")
        }
        if(shown==0)append(tr("Начните сбор и повторите подключение в нужном приложении."))
    }
}
