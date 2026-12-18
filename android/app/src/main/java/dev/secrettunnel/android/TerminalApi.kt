package dev.secrettunnel.android

import org.json.JSONObject

/** Typed host commands; the offline renderer never receives the SSH config. */
internal sealed class TerminalCommand {
    data class Open(val id:String,val size:TerminalSize):TerminalCommand()
    data class Poll(val id:String,val ack:Long):TerminalCommand()
    data class Status(val id:String):TerminalCommand()
    data class Input(val id:String,val data:String):TerminalCommand()
    data class Resize(val id:String,val size:TerminalSize):TerminalCommand()
    data class Close(val id:String):TerminalCommand()
    data class Touch(val id:String):TerminalCommand()
    final override fun toString()="TerminalCommand"
    fun json():JSONObject {
        if(this is Open)return JSONObject().put("op","open").put("id",id).put("size",size.json())
        val request=when(this){
            is Poll->JSONObject().put("op","poll").put("id",id).put("ack",ack)
            is Status->JSONObject().put("op","status").put("id",id)
            is Input->JSONObject().put("op","input").put("id",id).put("data",data)
            is Resize->JSONObject().put("op","resize").put("id",id).put("size",size.json())
            is Close->JSONObject().put("op","close").put("id",id)
            is Touch->JSONObject().put("op","touch").put("id",id)
            is Open->error("unreachable")
        }
        return JSONObject().put("op","action").put("request",request)
    }
}
internal object TerminalApi {
    fun request(command:TerminalCommand,config:String=""):TerminalFrame {
        NativeBridge.requireAvailable()
        val request=JSONObject().put("version",1).put("action",command.json())
        return decode(NativeBridge.terminalApi(config,request.toString()))
    }
    fun decode(raw:String):TerminalFrame = try {TerminalFrame.decode(TunnelApi.decode(raw))}
        catch(error:DriveFailure){throw error}
        catch(error:Exception){throw DriveFailure(DriveErrorCode.INTERNAL,"Не удалось обработать ответ ядра.")}
}
