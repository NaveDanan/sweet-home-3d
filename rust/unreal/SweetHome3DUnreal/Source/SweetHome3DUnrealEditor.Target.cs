using UnrealBuildTool;
using System.Collections.Generic;

public class SweetHome3DUnrealEditorTarget : TargetRules
{
    public SweetHome3DUnrealEditorTarget(TargetInfo Target) : base(Target)
    {
        Type = TargetType.Editor;
        DefaultBuildSettings = BuildSettingsVersion.Latest;
        IncludeOrderVersion = EngineIncludeOrderVersion.Latest;
        ExtraModuleNames.Add("SweetHome3DUnreal");
    }
}

