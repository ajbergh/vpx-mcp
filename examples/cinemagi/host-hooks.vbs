' Minimal CinemaGI host hooks for examples/cinemagi/strip-lighting.json.
' The table script keeps its own lamp array, pastes the GcBindAll block that
' --cinemagi-plan generates and hosts CinemaGI.vbs at its end.
Dim MyLamps(400)

Function GcLevel(ByVal n)
    GcLevel = CDbl(MyLamps(n))
End Function

Sub Table1_Init()
    GcInit
End Sub

Sub Table1_Timer_Timer()
    If gcReady Then GcFrame
End Sub

Sub Table1_KeyDown(ByVal keycode)
    If keycode = StartGameKey Then MyLamps(21) = 255 : GcInput 21
End Sub

Sub Table1_OptionEvent(ByVal eventId)
    gcOpt = (Table1.Option("CinemaGI baked light", 0, 1, 1, 1, 0, Array("Off", "On")) = 1)
    gcGain = Table1.Option("CinemaGI output", .2, 4, .05, 1, 1)
    GcApply
End Sub

Sub GcFollow()
End Sub

Sub GcBindAll()
    ' Run --cinemagi-plan --out to generate these lines and paste them here.
End Sub
