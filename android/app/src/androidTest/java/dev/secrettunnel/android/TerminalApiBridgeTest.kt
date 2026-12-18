package dev.secrettunnel.android

import org.junit.Assert.*
import org.junit.Test

class TerminalApiBridgeTest {
    @Test fun closeAndLateInputUseTypedContract() {
        val id="eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"
        assertEquals(TerminalPhase.CLOSED,TerminalApi.request(TerminalCommand.Close(id)).phase)
        assertEquals(TerminalPhase.CLOSED,TerminalApi.request(TerminalCommand.Close(id)).phase)
        try {TerminalApi.request(TerminalCommand.Input(id,"YQ=="));fail("late input accepted")}
        catch(error:DriveFailure){assertEquals(DriveErrorCode.NOT_FOUND,error.code)}
    }
    @Test fun malformedRequestAndUnsignedExitCodeAreValidated() {
        val response=NativeBridge.terminalApi("","{\"version\":1,\"action\":{\"op\":\"open\",\"id\":\"secret\",\"size\":{\"cols\":80,\"rows\":24}}}")
        assertFalse(response.contains("secret"))
        try {TerminalApi.decode(response);fail("invalid capability accepted")}
        catch(error:DriveFailure){assertEquals(DriveErrorCode.INVALID_REQUEST,error.code)}
        val frame=TerminalFrame.decode("""{"id":"fixture","phase":"closed","data":"","next":0,"pending":false,"exit_code":4294967295,"reason":null,"failure":null}""")
        assertEquals(4294967295L,frame.exitCode)
        try {TerminalFrame.decode(frame.json().put("exit_code",4294967296L));fail("u32 overflow accepted")}
        catch(expected:IllegalArgumentException){}
    }
}
