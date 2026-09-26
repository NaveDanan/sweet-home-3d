using UnrealBuildTool;
using System.Collections.Generic;

public class SweetHome3DUnrealTarget : TargetRules
{
    public SweetHome3DUnrealTarget(TargetInfo Target) : base(Target)
    {
        Type = TargetType.Game;
        DefaultBuildSettings = BuildSettingsVersion.Latest;
        IncludeOrderVersion = EngineIncludeOrderVersion.Latest;
        ExtraModuleNames.Add("SweetHome3DUnreal");
    }
}

