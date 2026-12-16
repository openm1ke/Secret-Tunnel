package dev.secrettunnel.android

import java.io.File

/** Typed adapter; Rust owns persistence and recovery policy. */
internal class DriveQueueJournal(file:File) {
    private val root=checkNotNull(file.parentFile).path
    private fun call(command:DriveControl)=DriveApi.control(root,command)
    fun read()=(call(DriveControl.Read) as DriveOutput.Recovery).value
    fun begin(server:String,request:DriveCommand):Long=checkNotNull((call(DriveControl.Begin(server,request)) as DriveOutput.Recovery).value).generation
    fun running(server:String,downloads:Boolean=false) {call(DriveControl.Running(server,downloads))}
    fun pause() {call(DriveControl.Pause)}
    fun suspend() {call(DriveControl.Suspend)}
    fun clear() {call(DriveControl.Clear)}
    fun network(available:Boolean) {call(DriveControl.Network(available))}
}
