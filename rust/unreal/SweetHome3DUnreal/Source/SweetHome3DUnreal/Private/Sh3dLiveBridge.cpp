#include "Sh3dLiveBridge.h"
#include "Sh3dSurroundingsVegetation.h"

#include "Dom/JsonObject.h"
#include "Components/SkyLightComponent.h"
#include "Components/DirectionalLightComponent.h"
#include "Components/MeshComponent.h"
#include "HAL/PlatformMisc.h"
#include "HAL/PlatformProcess.h"
#include "HAL/RunnableThread.h"
#include "Materials/MaterialInstanceDynamic.h"
#include "Misc/FileHelper.h"
#include "Misc/Paths.h"
#include "Policies/CondensedJsonPrintPolicy.h"
#include "Serialization/JsonReader.h"
#include "Serialization/JsonSerializer.h"

#if PLATFORM_WINDOWS
#include "Windows/AllowWindowsPlatformTypes.h"
#include <Windows.h>
#include <bcrypt.h>
#include "Windows/HideWindowsPlatformTypes.h"
#endif

namespace
{
uint16 ReadLe16(const uint8* Bytes)
{
    return static_cast<uint16>(Bytes[0]) | (static_cast<uint16>(Bytes[1]) << 8);
}

uint32 ReadLe32(const uint8* Bytes)
{
    return static_cast<uint32>(Bytes[0])
        | (static_cast<uint32>(Bytes[1]) << 8)
        | (static_cast<uint32>(Bytes[2]) << 16)
        | (static_cast<uint32>(Bytes[3]) << 24);
}

uint64 ReadLe64(const uint8* Bytes)
{
    uint64 Value = 0;
    for (int32 Index = 7; Index >= 0; --Index)
    {
        Value = (Value << 8) | Bytes[Index];
    }
    return Value;
}

FString BytesToLowerHex(const uint8* Bytes, int32 Length)
{
    static constexpr TCHAR Digits[] = TEXT("0123456789abcdef");
    FString Result;
    Result.Reserve(Length * 2);
    for (int32 Index = 0; Index < Length; ++Index)
    {
        Result.AppendChar(Digits[Bytes[Index] >> 4]);
        Result.AppendChar(Digits[Bytes[Index] & 0x0f]);
    }
    return Result;
}

FString FixedHex64(uint64 Value)
{
    return FString::Printf(TEXT("%016llx"), static_cast<unsigned long long>(Value));
}

bool JsonUInt16(const TSharedPtr<FJsonObject>& Object, const TCHAR* Name, uint16& Out)
{
    double Number = 0.0;
    if (!Object.IsValid() || !Object->TryGetNumberField(Name, Number)
        || !FMath::IsFinite(Number) || Number < 0.0 || Number > MAX_uint16
        || FMath::FloorToDouble(Number) != Number)
    {
        return false;
    }
    Out = static_cast<uint16>(Number);
    return true;
}

bool JsonUInt32(const TSharedPtr<FJsonObject>& Object, const TCHAR* Name, uint32& Out)
{
    double Number = 0.0;
    if (!Object.IsValid() || !Object->TryGetNumberField(Name, Number)
        || !FMath::IsFinite(Number) || Number < 0.0 || Number > MAX_uint32
        || FMath::FloorToDouble(Number) != Number)
    {
        return false;
    }
    Out = static_cast<uint32>(Number);
    return true;
}

bool JsonUInt64Exact(const TSharedPtr<FJsonObject>& Object, const TCHAR* Name, uint64& Out)
{
    FString Text;
    return Object.IsValid() && Object->TryGetStringField(Name, Text)
        && Sh3dLiveBridgeProtocol::ParseFixedHex64(Text, Out);
}

bool JsonByteLength(const TSharedPtr<FJsonObject>& Object, const TCHAR* Name, uint64& Out)
{
    double Number = 0.0;
    if (!Object.IsValid() || !Object->TryGetNumberField(Name, Number)
        || !FMath::IsFinite(Number) || Number < 0.0
        || Number > 9007199254740991.0 || FMath::FloorToDouble(Number) != Number)
    {
        return false;
    }
    Out = static_cast<uint64>(Number);
    return true;
}

bool JsonInt64Exact(const TSharedPtr<FJsonObject>& Object, const TCHAR* Name, int64& Out)
{
    double Number = 0.0;
    if (!Object.IsValid() || !Object->TryGetNumberField(Name, Number)
        || !FMath::IsFinite(Number)
        || Number < -9007199254740991.0 || Number > 9007199254740991.0
        || FMath::FloorToDouble(Number) != Number)
    {
        return false;
    }
    Out = static_cast<int64>(Number);
    return true;
}

bool JsonVector3(const TSharedPtr<FJsonObject>& Object, const TCHAR* Name, FVector& Out)
{
    const TArray<TSharedPtr<FJsonValue>>* Values = nullptr;
    if (!Object.IsValid() || !Object->TryGetArrayField(Name, Values)
        || !Values || Values->Num() != 3)
    {
        return false;
    }
    double Components[3] = {};
    for (int32 Index = 0; Index < 3; ++Index)
    {
        if (!(*Values)[Index].IsValid() || !(*Values)[Index]->TryGetNumber(Components[Index])
            || !FMath::IsFinite(Components[Index]))
        {
            return false;
        }
    }
    Out = FVector(Components[0], Components[1], Components[2]);
    return true;
}

bool IsFiniteCameraProjectionOffset(const FVector2D& Offset)
{
    // The wire values and projection matrix use float32, even though
    // FVector2D stores doubles in this engine configuration.
    return FMath::IsFinite(Offset.X) && FMath::IsFinite(Offset.Y)
        && FMath::IsFinite(static_cast<float>(Offset.X))
        && FMath::IsFinite(static_cast<float>(Offset.Y));
}

bool JsonCameraProjectionOffset(const TSharedPtr<FJsonObject>& Object, FVector2D& Out)
{
    Out = FVector2D::ZeroVector;
    if (!Object.IsValid()) return false;
    const TSharedPtr<FJsonValue>* Value = Object->Values.Find(TEXT("projection_offset"));
    if (!Value) return true;
    if (!Value->IsValid() || (*Value)->Type != EJson::Array) return false;
    const TArray<TSharedPtr<FJsonValue>>& Components = (*Value)->AsArray();
    if (Components.Num() != 2) return false;
    double Numbers[2] = {};
    for (int32 Index = 0; Index < 2; ++Index)
    {
        if (!Components[Index].IsValid() || Components[Index]->Type != EJson::Number
            || !Components[Index]->TryGetNumber(Numbers[Index]))
        {
            return false;
        }
    }
    const FVector2D Offset(Numbers[0], Numbers[1]);
    if (!IsFiniteCameraProjectionOffset(Offset)) return false;
    Out = FVector2D(static_cast<float>(Offset.X), static_cast<float>(Offset.Y));
    return true;
}

TArray<TSharedPtr<FJsonValue>> JsonVector3(const FVector& Value)
{
    TArray<TSharedPtr<FJsonValue>> Result;
    Result.Reserve(3);
    Result.Add(MakeShared<FJsonValueNumber>(Value.X));
    Result.Add(MakeShared<FJsonValueNumber>(Value.Y));
    Result.Add(MakeShared<FJsonValueNumber>(Value.Z));
    return Result;
}

TSharedPtr<FJsonObject> ObjectField(const TSharedPtr<FJsonObject>& Object, const TCHAR* Name)
{
    const TSharedPtr<FJsonObject>* Value = nullptr;
    return Object.IsValid() && Object->TryGetObjectField(Name, Value) && Value ? *Value : nullptr;
}

bool ComputeSha256Impl(const uint8* Data, uint64 Length, FString& OutHex)
{
    if (Length > MAX_uint32)
    {
        return false;
    }
#if PLATFORM_WINDOWS
    static constexpr uint8 EmptyInput = 0;
    const uint8* Input = Length == 0 ? &EmptyInput : Data;
    if (!Input)
    {
        return false;
    }
    BCRYPT_ALG_HANDLE Algorithm = nullptr;
    if (BCryptOpenAlgorithmProvider(
            &Algorithm,
            BCRYPT_SHA256_ALGORITHM,
            nullptr,
            0) < 0)
    {
        return false;
    }
    uint8 Digest[32] = {};
    const NTSTATUS Status = BCryptHash(
        Algorithm,
        nullptr,
        0,
        const_cast<PUCHAR>(reinterpret_cast<const UCHAR*>(Input)),
        static_cast<ULONG>(Length),
        Digest,
        UE_ARRAY_COUNT(Digest));
    BCryptCloseAlgorithmProvider(Algorithm, 0);
    if (Status < 0)
    {
        return false;
    }
    OutHex = BytesToLowerHex(Digest, UE_ARRAY_COUNT(Digest));
    return true;
#else
    OutHex.Reset();
    return false;
#endif
}

bool IsSafeManifestBasename(const FString& Name)
{
    return !Name.IsEmpty()
        && FPaths::IsRelative(Name)
        && FPaths::GetCleanFilename(Name) == Name
        && !Name.Contains(TEXT(".."))
        && !Name.Contains(TEXT("/"))
        && !Name.Contains(TEXT("\\"));
}

bool IsResolvedInsideRoot(const FString& Root, const FString& Path)
{
#if PLATFORM_WINDOWS
    const auto ResolveFinal = [](const FString& Value, bool bDirectory, FString& Out)
    {
        const DWORD Flags = bDirectory ? FILE_FLAG_BACKUP_SEMANTICS : FILE_ATTRIBUTE_NORMAL;
        HANDLE Handle = CreateFileW(
            *Value,
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            nullptr,
            OPEN_EXISTING,
            Flags,
            nullptr);
        if (Handle == INVALID_HANDLE_VALUE)
        {
            return false;
        }
        TArray<WCHAR> Buffer;
        Buffer.SetNumUninitialized(32768);
        const DWORD Length = GetFinalPathNameByHandleW(
            Handle, Buffer.GetData(), Buffer.Num(), FILE_NAME_NORMALIZED | VOLUME_NAME_DOS);
        CloseHandle(Handle);
        if (Length == 0 || Length >= static_cast<DWORD>(Buffer.Num()))
        {
            return false;
        }
        Out = FString(Length, Buffer.GetData()).ToLower();
        return true;
    };
    FString FinalRoot;
    FString ResolvedFile;
    return ResolveFinal(Root, true, FinalRoot)
        && ResolveFinal(Path, false, ResolvedFile)
        && ResolvedFile.StartsWith(FinalRoot + TEXT("\\"), ESearchCase::CaseSensitive);
#else
    return FPaths::IsUnderDirectory(Path, Root);
#endif
}

bool ParsePublication(
    const TSharedPtr<FJsonObject>& Object,
    uint64& OutGeneration,
    FString& OutSha)
{
    return JsonUInt64Exact(Object, TEXT("model_generation"), OutGeneration)
        && Object->TryGetStringField(TEXT("publication_sha256"), OutSha)
        && Sh3dLiveBridgeProtocol::IsLowerHex(OutSha, 64);
}

bool ParsePublication(
    const TSharedPtr<FJsonObject>& Object,
    FSh3dPublicationIdentity& Out)
{
    return ParsePublication(Object, Out.ModelGeneration, Out.PublicationSha256);
}

bool ParseSceneObjectTransform(
    const TSharedPtr<FJsonObject>& Object,
    FSh3dSceneObjectTransform& Out)
{
    const TArray<TSharedPtr<FJsonValue>>* Rotation = nullptr;
    if (!JsonVector3(Object, TEXT("translation_cm"), Out.TranslationCm)
        || !JsonVector3(Object, TEXT("scale"), Out.Scale)
        || Out.Scale.IsNearlyZero()
        || !Object.IsValid() || !Object->TryGetArrayField(TEXT("rotation_xyzw"), Rotation)
        || !Rotation || Rotation->Num() != 4)
    {
        return false;
    }
    double Components[4] = {};
    for (int32 Index = 0; Index < 4; ++Index)
    {
        if (!(*Rotation)[Index].IsValid() || !(*Rotation)[Index]->TryGetNumber(Components[Index])
            || !FMath::IsFinite(Components[Index]))
        {
            return false;
        }
    }
    Out.Rotation = FQuat(Components[0], Components[1], Components[2], Components[3]);
    return !Out.Rotation.ContainsNaN()
        && Out.Rotation.SizeSquared() > UE_SMALL_NUMBER
        && Out.Rotation.IsNormalized();
}

bool ParseSceneObject(
    const TSharedPtr<FJsonObject>& Object,
    FSh3dSceneObjectDescriptor& Out)
{
    return Object.IsValid()
        && Object->TryGetStringField(TEXT("scene_object_id"), Out.SceneObjectId)
        && !Out.SceneObjectId.IsEmpty()
        && Object->TryGetStringField(TEXT("visual_asset_id"), Out.VisualAssetId)
        && Sh3dLiveBridgeProtocol::IsLowerHex(Out.VisualAssetId, 64)
        && ParseSceneObjectTransform(ObjectField(Object, TEXT("transform")), Out.Transform)
        && Object->TryGetBoolField(TEXT("visible"), Out.bVisible);
}

bool ParseVisualAsset(
    const TSharedPtr<FJsonObject>& Object,
    FSh3dVisualAssetDescriptor& Out,
    uint32 SceneFormatVersion = Sh3dLiveBridgeProtocol::SceneFormatVersion)
{
    const TArray<TSharedPtr<FJsonValue>>* Sections = nullptr;
    if (!Object.IsValid()
        || !Object->TryGetStringField(TEXT("visual_asset_id"), Out.VisualAssetId)
        || !Sh3dLiveBridgeProtocol::IsLowerHex(Out.VisualAssetId, 64)
        || !Object->TryGetStringField(TEXT("geometry_revision"), Out.GeometryRevision)
        || !Sh3dLiveBridgeProtocol::IsLowerHex(Out.GeometryRevision, 64)
        || !Object->TryGetStringField(TEXT("geometry_file"), Out.GeometryFile)
        || Out.GeometryFile.IsEmpty()
        || !Object->TryGetArrayField(TEXT("sections"), Sections) || !Sections)
    {
        return false;
    }
    Out.Sections = *Sections;
    for (const auto& Value : Out.Sections)
    {
        const TSharedPtr<FJsonObject> Section = Value.IsValid() ? Value->AsObject() : nullptr;
        const TSharedPtr<FJsonObject> Family = ObjectField(Section, TEXT("family"));
        if (Family.IsValid())
        {
            const TSharedPtr<FJsonValue>* Optical = Family->Values.Find(TEXT("optical_surface"));
            if (Optical && Optical->IsValid() && (*Optical)->Type != EJson::Null
                && SceneFormatVersion != Sh3dLiveBridgeProtocol::OpticalSceneFormatVersion) return false;
        }
    }
    return true;
}

bool ParseMaterialFamily(
    const TSharedPtr<FJsonObject>& Object,
    FSh3dMaterialShaderFamily& Out)
{
    FString AlphaMode;
    Out.bThinTranslucent = false;
    if (!Object.IsValid()
        || !Object->TryGetStringField(TEXT("alpha_mode"), AlphaMode)
        || !Object->TryGetBoolField(TEXT("two_sided"), Out.bTwoSided)
        || !Object->TryGetBoolField(TEXT("casts_shadow"), Out.bCastsShadow))
    {
        return false;
    }
    if (Object->HasField(TEXT("thin_translucent"))
        && !Object->TryGetBoolField(TEXT("thin_translucent"), Out.bThinTranslucent))
    {
        return false;
    }
    if (AlphaMode == TEXT("opaque"))
    {
        Out.AlphaMode = ESh3dMaterialAlphaMode::Opaque;
    }
    else if (AlphaMode == TEXT("masked"))
    {
        Out.AlphaMode = ESh3dMaterialAlphaMode::Masked;
    }
    else if (AlphaMode == TEXT("translucent"))
    {
        Out.AlphaMode = ESh3dMaterialAlphaMode::Translucent;
    }
    else
    {
        return false;
    }
    return (!Out.bThinTranslucent || Out.AlphaMode == ESh3dMaterialAlphaMode::Translucent)
        && Sh3dMaterialRuntime::ParseOpticalFamily(*Object, Out);
}

bool ParseMaterialState(
    const TSharedPtr<FJsonObject>& Object,
    FSh3dMaterialState& Out)
{
    const TArray<TSharedPtr<FJsonValue>>* Color = nullptr;
    double Components[4] = {};
    double Roughness = 0.0;
    double Specular = 0.0;
    double Metallic = 0.0;
    double Opacity = 0.0;
    if (!Object.IsValid()
        || !Object->TryGetArrayField(TEXT("base_color_linear"), Color) || !Color
        || Color->Num() != 4
        || !Object->TryGetNumberField(TEXT("roughness"), Roughness)
        || !Object->TryGetNumberField(TEXT("specular"), Specular)
        || !Object->TryGetNumberField(TEXT("metallic"), Metallic)
        || !Object->TryGetNumberField(TEXT("opacity"), Opacity))
    {
        return false;
    }
    for (int32 Index = 0; Index < 4; ++Index)
    {
        if (!(*Color)[Index].IsValid() || !(*Color)[Index]->TryGetNumber(Components[Index])
            || !FMath::IsFinite(Components[Index]))
        {
            return false;
        }
    }
    Out.BaseColorLinear = FLinearColor(Components[0], Components[1], Components[2], Components[3]);
    Out.Roughness = static_cast<float>(Roughness);
    Out.Specular = static_cast<float>(Specular);
    Out.Metallic = static_cast<float>(Metallic);
    Out.Opacity = static_cast<float>(Opacity);
    Out.TechnicalTextureAssetIds.Reset();
    Out.bMetallicRoughnessPacked = false;
    Object->TryGetBoolField(TEXT("metallic_roughness_packed"), Out.bMetallicRoughnessPacked);
    const TSharedPtr<FJsonObject>* Technical = nullptr;
    if (Object->TryGetObjectField(TEXT("technical_texture_asset_ids"), Technical) && Technical)
    {
        for (const auto& Entry : (*Technical)->Values)
        {
            FString Id;
            if ((Entry.Key != TEXT("normal") && Entry.Key != TEXT("roughness")
                && Entry.Key != TEXT("metallic") && Entry.Key != TEXT("ao")
                && Entry.Key != TEXT("height") && Entry.Key != TEXT("emissive"))
                || !Entry.Value->TryGetString(Id) || !Sh3dLiveBridgeProtocol::IsLowerHex(Id, 64))
            {
                return false;
            }
            Out.TechnicalTextureAssetIds.Add(FString(*Entry.Key), Id);
        }
    }
    const TSharedPtr<FJsonValue>* Texture = Object->Values.Find(TEXT("texture_asset_id"));
    if (!Texture || !Texture->IsValid())
    {
        return false;
    }
    if ((*Texture)->Type == EJson::Null)
    {
        Out.TextureAssetId.Reset();
    }
    else if (!(*Texture)->TryGetString(Out.TextureAssetId)
        || !Sh3dLiveBridgeProtocol::IsLowerHex(Out.TextureAssetId, 64))
    {
        return false;
    }
    return Sh3dMaterialRuntime::ParseEmissionIntent(*Object, Out)
        && Sh3dMaterialRuntime::ParseOpticalState(*Object, Out)
        && Sh3dMaterialRuntime::IsValidState(Out);
}

bool ParseTextureVisualAsset(
    const TSharedPtr<FJsonObject>& Object,
    FSh3dTextureVisualAssetDescriptor& Out)
{
    return Object.IsValid()
        && Object->TryGetStringField(TEXT("texture_asset_id"), Out.TextureAssetId)
        && Sh3dLiveBridgeProtocol::IsLowerHex(Out.TextureAssetId, 64)
        && Object->TryGetStringField(TEXT("texture_file"), Out.TextureFile)
        && !Out.TextureFile.IsEmpty()
        && Object->TryGetStringField(TEXT("texture_revision"), Out.TextureRevision)
        && Sh3dLiveBridgeProtocol::IsLowerHex(Out.TextureRevision, 64)
        && Out.TextureAssetId == Out.TextureRevision;
}

bool ExpectedMaterialBindingId(
    const FString& SceneObjectId,
    uint32 SectionIndex,
    FString& OutBindingId)
{
    static constexpr ANSICHAR Domain[] = "SH3D-MATERIAL-BINDING-1";
    const FTCHARToUTF8 ObjectIdUtf8(*SceneObjectId);
    TArray<uint8> Bytes;
    Bytes.Reserve(sizeof(Domain) + 8 + ObjectIdUtf8.Length() + 4);
    Bytes.Append(reinterpret_cast<const uint8*>(Domain), sizeof(Domain));
    const uint64 ObjectIdLength = static_cast<uint64>(ObjectIdUtf8.Length());
    for (int32 Index = 0; Index < 8; ++Index)
    {
        Bytes.Add(static_cast<uint8>(ObjectIdLength >> (Index * 8)));
    }
    Bytes.Append(
        reinterpret_cast<const uint8*>(ObjectIdUtf8.Get()),
        ObjectIdUtf8.Length());
    for (int32 Index = 0; Index < 4; ++Index)
    {
        Bytes.Add(static_cast<uint8>(SectionIndex >> (Index * 8)));
    }
    return ComputeSha256Impl(Bytes.GetData(), Bytes.Num(), OutBindingId);
}

bool IsValidMaterialBindingState(const FSh3dMaterialBindingDescriptor& Binding)
{
    return Sh3dMaterialRuntime::IsValidBinding(Binding);
}

bool ParseOptionalSceneFormat(const TSharedPtr<FJsonObject>& Object, uint32& Out)
{
    Out = Sh3dLiveBridgeProtocol::SceneFormatVersion;
    return Object.IsValid()
        && (!Object->HasField(TEXT("scene_format_version"))
            || JsonUInt32(Object, TEXT("scene_format_version"), Out))
        && Sh3dLiveBridgeProtocol::IsSupportedSceneFormat(Out);
}

bool ParseMaterialBinding(
    const TSharedPtr<FJsonObject>& Object,
    FSh3dMaterialBindingDescriptor& Out,
    uint32 SceneFormatVersion = Sh3dLiveBridgeProtocol::SceneFormatVersion)
{
    if (!(Object.IsValid()
        && Object->TryGetStringField(TEXT("material_binding_id"), Out.MaterialBindingId)
        && Sh3dLiveBridgeProtocol::IsLowerHex(Out.MaterialBindingId, 64)
        && Object->TryGetStringField(TEXT("scene_object_id"), Out.SceneObjectId)
        && !Out.SceneObjectId.IsEmpty()
        && JsonUInt32(Object, TEXT("section_index"), Out.SectionIndex)
        && ParseMaterialFamily(ObjectField(Object, TEXT("family")), Out.Family)
        && ParseMaterialState(ObjectField(Object, TEXT("state")), Out.State)))
    {
        return false;
    }
    FString ExpectedId;
    return ExpectedMaterialBindingId(Out.SceneObjectId, Out.SectionIndex, ExpectedId)
        && Out.MaterialBindingId == ExpectedId
        && (Out.Family.OpticalSurface == ESh3dOpticalSurface::None
            || SceneFormatVersion == Sh3dLiveBridgeProtocol::OpticalSceneFormatVersion)
        && IsValidMaterialBindingState(Out);
}

bool ParseOptionalString(
    const TSharedPtr<FJsonObject>& Object,
    const TCHAR* Name,
    FString& Out)
{
    if (!Object.IsValid())
    {
        return false;
    }
    const TSharedPtr<FJsonValue>* Value = Object->Values.Find(Name);
    if (!Value || !Value->IsValid())
    {
        return false;
    }
    if ((*Value)->Type == EJson::Null)
    {
        Out.Reset();
        return true;
    }
    return (*Value)->TryGetString(Out) && !Out.IsEmpty();
}

bool ParseOptionalVector3(
    const TSharedPtr<FJsonObject>& Object,
    const TCHAR* Name,
    TOptional<FVector>& Out)
{
    if (!Object.IsValid())
    {
        return false;
    }
    const TSharedPtr<FJsonValue>* Value = Object->Values.Find(Name);
    if (!Value || !Value->IsValid())
    {
        return false;
    }
    if ((*Value)->Type == EJson::Null)
    {
        Out.Reset();
        return true;
    }
    FVector Parsed;
    if (!JsonVector3(Object, Name, Parsed))
    {
        return false;
    }
    Out = Parsed;
    return true;
}

bool ParseOptionalFloat(
    const TSharedPtr<FJsonObject>& Object,
    const TCHAR* Name,
    TOptional<float>& Out)
{
    if (!Object.IsValid())
    {
        return false;
    }
    const TSharedPtr<FJsonValue>* Value = Object->Values.Find(Name);
    if (!Value || !Value->IsValid())
    {
        return false;
    }
    if ((*Value)->Type == EJson::Null)
    {
        Out.Reset();
        return true;
    }
    double Parsed = 0.0;
    if (!(*Value)->TryGetNumber(Parsed)
        || !FMath::IsFinite(Parsed)
        || !FMath::IsFinite(static_cast<float>(Parsed)))
    {
        return false;
    }
    Out = static_cast<float>(Parsed);
    return true;
}

bool IsValidLight(const FSh3dLightDescriptor& Light);
bool IsValidEnvironment(const FSh3dEnvironmentState& Environment);

bool ParseLight(
    const TSharedPtr<FJsonObject>& Object,
    FSh3dLightDescriptor& Out)
{
    FString Kind;
    double Intensity = 0.0;
    FVector Color = FVector::ZeroVector;
    if (!Object.IsValid()
        || !Object->TryGetStringField(TEXT("light_id"), Out.LightId)
        || Out.LightId.IsEmpty()
        || Out.LightId.TrimStartAndEnd() != Out.LightId
        || !Object->TryGetStringField(TEXT("kind"), Kind)
        || !ParseOptionalString(Object, TEXT("owner_id"), Out.OwnerId)
        || !Object->TryGetBoolField(TEXT("visible"), Out.bVisible)
        || !Object->TryGetNumberField(TEXT("intensity"), Intensity)
        || !FMath::IsFinite(Intensity)
        || !FMath::IsFinite(static_cast<float>(Intensity))
        || !JsonVector3(Object, TEXT("color_linear"), Color)
        || !ParseOptionalVector3(Object, TEXT("position_cm"), Out.PositionCm)
        || !ParseOptionalVector3(Object, TEXT("direction"), Out.Direction)
        || !ParseOptionalFloat(Object, TEXT("source_radius_cm"), Out.SourceRadiusCm)
        || !ParseOptionalFloat(Object, TEXT("attenuation_radius_cm"), Out.AttenuationRadiusCm))
    {
        return false;
    }
    if (Kind == TEXT("ambient"))
    {
        Out.Kind = ESh3dLightKind::Ambient;
    }
    else if (Kind == TEXT("directional"))
    {
        Out.Kind = ESh3dLightKind::Directional;
    }
    else if (Kind == TEXT("point"))
    {
        Out.Kind = ESh3dLightKind::Point;
    }
    else
    {
        return false;
    }
    Out.Intensity = static_cast<float>(Intensity);
    Out.ColorLinear = FLinearColor(Color.X, Color.Y, Color.Z, 1.0f);
    return IsValidLight(Out);
}

bool ParseEnvironment(
    const TSharedPtr<FJsonObject>& Object,
    FSh3dEnvironmentState& Out)
{
    FVector Ground;
    FVector Sky;
    FVector Ambient;
    double WallsAlpha = 0.0;
    if (!JsonVector3(Object, TEXT("ground_color_linear"), Ground)
        || !JsonVector3(Object, TEXT("sky_color_linear"), Sky)
        || !JsonVector3(Object, TEXT("light_color_linear"), Ambient)
        || !Object->TryGetStringField(TEXT("drawing_mode"), Out.DrawingMode)
        || !Object->TryGetNumberField(TEXT("walls_alpha"), WallsAlpha)
        || !FMath::IsFinite(WallsAlpha)
        || !FMath::IsFinite(static_cast<float>(WallsAlpha)))
    {
        return false;
    }
    Out.GroundColorLinear = FLinearColor(Ground.X, Ground.Y, Ground.Z, 1.0f);
    Out.SkyColorLinear = FLinearColor(Sky.X, Sky.Y, Sky.Z, 1.0f);
    Out.LightColorLinear = FLinearColor(Ambient.X, Ambient.Y, Ambient.Z, 1.0f);
    Out.WallsAlpha = static_cast<float>(WallsAlpha);
    if (!FSh3dSkySettings::Parse(*Object, Out.RealisticSky)) return false;
    Object->TryGetBoolField(TEXT("terrain_presented"), Out.bTerrainPresented);
    Object->TryGetBoolField(TEXT("hide_surroundings"), Out.bHideSurroundings);
    FString VegetationError;
    if (!Sh3dSurroundingsVegetation::Parse(*Object, Out.SurroundingsVegetationInstances, VegetationError))
    {
        return false;
    }
    return IsValidEnvironment(Out);
}

bool ParseEnvironmentResource(
    const TSharedPtr<FJsonValue>& Value,
    ESh3dEnvironmentResource& Out)
{
    FString Name;
    if (!Value.IsValid() || !Value->TryGetString(Name))
    {
        return false;
    }
    if (Name == TEXT("ground"))
    {
        Out = ESh3dEnvironmentResource::Ground;
    }
    else if (Name == TEXT("sky"))
    {
        Out = ESh3dEnvironmentResource::Sky;
    }
    else if (Name == TEXT("ambient_lighting"))
    {
        Out = ESh3dEnvironmentResource::AmbientLighting;
    }
    else if (Name == TEXT("walls"))
    {
        Out = ESh3dEnvironmentResource::Walls;
    }
    else if (Name == TEXT("drawing_mode"))
    {
        Out = ESh3dEnvironmentResource::DrawingMode;
    }
    else
    {
        return false;
    }
    return true;
}

bool ParseStringArray(
    const TSharedPtr<FJsonObject>& Object,
    const TCHAR* Name,
    TArray<FString>& Out)
{
    const TArray<TSharedPtr<FJsonValue>>* Values = nullptr;
    if (!Object.IsValid() || !Object->TryGetArrayField(Name, Values) || !Values)
    {
        return false;
    }
    Out.Reset(Values->Num());
    for (const TSharedPtr<FJsonValue>& Value : *Values)
    {
        FString Identity;
        if (!Value.IsValid() || !Value->TryGetString(Identity) || Identity.IsEmpty())
        {
            return false;
        }
        Out.Add(MoveTemp(Identity));
    }
    return true;
}

bool ParseSceneObjectGroup(
    const TSharedPtr<FJsonObject>& Object,
    FSh3dSceneObjectGroupDescriptor& Out)
{
    return Object.IsValid()
        && Object->TryGetStringField(TEXT("scene_object_id"), Out.SceneObjectId)
        && !Out.SceneObjectId.IsEmpty()
        && ParseOptionalString(Object, TEXT("parent_scene_object_id"), Out.ParentSceneObjectId)
        && ParseStringArray(Object, TEXT("child_scene_object_ids"), Out.ChildSceneObjectIds)
        && Object->TryGetBoolField(TEXT("visible"), Out.bVisible);
}

bool ParseInteraction(
    const TSharedPtr<FJsonObject>& Object,
    FSh3dSceneInteractionState& Out)
{
    return ParseOptionalString(Object, TEXT("hovered_scene_object_id"), Out.HoveredSceneObjectId)
        && ParseStringArray(Object, TEXT("selected_scene_object_ids"), Out.SelectedSceneObjectIds)
        && ParseStringArray(Object, TEXT("highlighted_scene_object_ids"), Out.HighlightedSceneObjectIds);
}

FString SerializeObject(const TSharedRef<FJsonObject>& Object)
{
    FString Result;
    const TSharedRef<TJsonWriter<TCHAR, TCondensedJsonPrintPolicy<TCHAR>>> Writer =
        TJsonWriterFactory<TCHAR, TCondensedJsonPrintPolicy<TCHAR>>::Create(&Result);
    FJsonSerializer::Serialize(Object, Writer);
    return Result;
}
}

namespace Sh3dLiveBridgeProtocol
{
bool ComputeSha256(TConstArrayView<uint8> Bytes, FString& OutHex)
{
    return ComputeSha256Impl(Bytes.GetData(), static_cast<uint64>(Bytes.Num()), OutHex);
}

bool ParseFixedHex64(const FString& Text, uint64& OutValue)
{
    if (!IsLowerHex(Text, 16))
    {
        return false;
    }
    uint64 Value = 0;
    for (const TCHAR Character : Text)
    {
        Value <<= 4;
        Value |= Character <= TEXT('9') ? Character - TEXT('0') : Character - TEXT('a') + 10;
    }
    OutValue = Value;
    return true;
}

bool IsLowerHex(const FString& Text, int32 Length)
{
    if (Text.Len() != Length)
    {
        return false;
    }
    for (const TCHAR Character : Text)
    {
        if (!((Character >= TEXT('0') && Character <= TEXT('9'))
            || (Character >= TEXT('a') && Character <= TEXT('f'))))
        {
            return false;
        }
    }
    return true;
}

bool ParseMappedHeader(
    TConstArrayView<uint8> Bytes,
    FSh3dMappedPayloadHeader& OutHeader,
    FString& OutError)
{
    if (Bytes.Num() < MappedHeaderSize)
    {
        OutError = TEXT("mapped payload is shorter than its 128-byte header");
        return false;
    }
    static constexpr uint8 Magic[8] = {'S', 'H', '3', 'D', 'M', 'M', '0', '1'};
    if (FMemory::Memcmp(Bytes.GetData(), Magic, UE_ARRAY_COUNT(Magic)) != 0)
    {
        OutError = TEXT("mapped payload has an invalid magic value");
        return false;
    }
    for (int32 Index = 112; Index < 128; ++Index)
    {
        if (Bytes[Index] != 0)
        {
            OutError = TEXT("mapped payload reserved header bytes are non-zero");
            return false;
        }
    }
    OutHeader.HeaderVersion = ReadLe16(Bytes.GetData() + 8);
    OutHeader.Kind = static_cast<ESh3dMappedPayloadKind>(ReadLe16(Bytes.GetData() + 10));
    OutHeader.PayloadFormatVersion = ReadLe32(Bytes.GetData() + 12);
    OutHeader.ModelGeneration = ReadLe64(Bytes.GetData() + 16);
    OutHeader.MappingId = BytesToLowerHex(Bytes.GetData() + 24, 16);
    OutHeader.PublicationSha256 = BytesToLowerHex(Bytes.GetData() + 40, 32);
    OutHeader.PayloadSha256 = BytesToLowerHex(Bytes.GetData() + 72, 32);
    OutHeader.PayloadLength = ReadLe64(Bytes.GetData() + 104);
    return true;
}

bool ValidateMappedHeader(
    const FSh3dMappedPayloadHeader& Header,
    ESh3dMappedPayloadKind ExpectedKind,
    uint16 ExpectedPayloadFormatVersion,
    uint64 ExpectedGeneration,
    const FString& ExpectedMappingId,
    const FString& ExpectedPublicationSha256,
    const FString& ExpectedPayloadSha256,
    uint64 ExpectedPayloadLength,
    FString& OutError)
{
    if (Header.HeaderVersion != MappedHeaderVersion
        || Header.Kind != ExpectedKind
        || Header.PayloadFormatVersion != ExpectedPayloadFormatVersion
        || Header.ModelGeneration != ExpectedGeneration
        || Header.MappingId != ExpectedMappingId
        || Header.PublicationSha256 != ExpectedPublicationSha256
        || Header.PayloadSha256 != ExpectedPayloadSha256
        || Header.PayloadLength != ExpectedPayloadLength)
    {
        OutError = TEXT("mapped payload header does not match its signed control reference");
        return false;
    }
    return true;
}
}

bool FSh3dCameraSunState::operator==(const FSh3dCameraSunState& Other) const
{
    return Direction == Other.Direction
        && ColorLinear == Other.ColorLinear
        && bDaylight == Other.bDaylight;
}

void FSh3dLiveConnectionTelemetry::RecordConnecting()
{
    ++ConnectAttempts;
    State = static_cast<uint8>(ESh3dLiveConnectionState::Connecting);
}

void FSh3dLiveConnectionTelemetry::RecordConnectFailure(uint32 Win32Error)
{
    LastWin32Error = Win32Error;
    State = static_cast<uint8>(ESh3dLiveConnectionState::Connecting);
}

void FSh3dLiveConnectionTelemetry::RecordConnected()
{
    ++ConnectedCount;
    State = static_cast<uint8>(ESh3dLiveConnectionState::Connected);
}

void FSh3dLiveConnectionTelemetry::RecordEnvelope()
{
    ++EnvelopeCount;
}

void FSh3dLiveConnectionTelemetry::RecordNegotiated()
{
    State = static_cast<uint8>(ESh3dLiveConnectionState::Negotiated);
}

void FSh3dLiveConnectionTelemetry::RecordDisconnected(uint32 Win32Error)
{
    if (Win32Error != 0)
    {
        LastWin32Error = Win32Error;
    }
    State = static_cast<uint8>(ESh3dLiveConnectionState::Connecting);
}

void FSh3dLiveConnectionTelemetry::RecordStopped()
{
    State = static_cast<uint8>(ESh3dLiveConnectionState::Stopped);
}

FSh3dLiveConnectionSnapshot FSh3dLiveConnectionTelemetry::Snapshot() const
{
    FSh3dLiveConnectionSnapshot Result;
    Result.State = static_cast<ESh3dLiveConnectionState>(State.Load());
    Result.LastWin32Error = LastWin32Error.Load();
    Result.ConnectAttempts = ConnectAttempts.Load();
    Result.ConnectedCount = ConnectedCount.Load();
    Result.EnvelopeCount = EnvelopeCount.Load();
    return Result;
}

bool FSh3dCameraStateUpdate::operator==(const FSh3dCameraStateUpdate& Other) const
{
    return ModelGeneration == Other.ModelGeneration
        && CameraSequence == Other.CameraSequence
        && CameraKind == Other.CameraKind
        && PositionCm == Other.PositionCm
        && Forward == Other.Forward
        && Up == Other.Up
        && HorizontalFieldOfViewDegrees == Other.HorizontalFieldOfViewDegrees
        && ProjectionOffset == Other.ProjectionOffset
        && TimeEpochMillis == Other.TimeEpochMillis
        && Sun == Other.Sun;
}

bool FSh3dCameraStateInbox::Submit(const FSh3dCameraStateUpdate& Update, FString& OutError)
{
    FScopeLock Lock(&Mutex);
    if (Update.ModelGeneration == 0 || Update.CameraSequence == 0)
    {
        OutError = TEXT("camera Model Generation and sequence must be non-zero");
        return false;
    }
    if (!IsFiniteCameraProjectionOffset(Update.ProjectionOffset))
    {
        OutError = TEXT("camera projection offset must contain finite float32 clip units");
        return false;
    }
    if (LatestAccepted.IsSet())
    {
        if (Update.ModelGeneration < LatestAccepted->ModelGeneration
            || Update.CameraSequence < LatestAccepted->CameraSequence)
        {
            OutError = TEXT("camera State Update was stale");
            return false;
        }
        if (Update.CameraSequence == LatestAccepted->CameraSequence)
        {
            if (!(Update == LatestAccepted.GetValue()))
            {
                OutError = TEXT("camera State Update changed within one sequence");
                return false;
            }
            return true;
        }
    }
    LatestAccepted = Update;
    Pending = Update;
    OutError.Reset();
    return true;
}

bool FSh3dCameraStateInbox::ConsumeNewest(FSh3dCameraStateUpdate& OutUpdate)
{
    FScopeLock Lock(&Mutex);
    if (!Pending.IsSet())
    {
        return false;
    }
    OutUpdate = MoveTemp(Pending.GetValue());
    Pending.Reset();
    return true;
}

uint64 FSh3dCameraStateInbox::GetLatestAcceptedSequence() const
{
    FScopeLock Lock(&Mutex);
    return LatestAccepted.IsSet() ? LatestAccepted->CameraSequence : 0;
}

bool FSh3dViewportStateUpdate::operator==(const FSh3dViewportStateUpdate& Other) const
{
    return ModelGeneration == Other.ModelGeneration
        && ViewportSequence == Other.ViewportSequence
        && ConvergenceGate == Other.ConvergenceGate
        && Quality == Other.Quality
        && bVisible == Other.bVisible
        && bRenderSuspended == Other.bRenderSuspended
        && PhysicalSize == Other.PhysicalSize
        && CutWalls == Other.CutWalls
        && HiddenObjects == Other.HiddenObjects
        && InternalSize == Other.InternalSize;
}

bool FSh3dViewportStateInbox::Submit(const FSh3dViewportStateUpdate& Update, FString& OutError)
{
    FScopeLock Lock(&Mutex);
    if (Update.ModelGeneration == 0 || Update.ViewportSequence == 0
        || Update.ConvergenceGate != Update.ModelGeneration
        || Update.PhysicalSize.X <= 0 || Update.PhysicalSize.Y <= 0
        || Update.InternalSize.X <= 0 || Update.InternalSize.Y <= 0
        || (Update.bVisible && !Update.bRenderSuspended && Update.InternalSize.Y < 720)
        || (!Update.bVisible && !Update.bRenderSuspended))
    {
        OutError = TEXT("viewport State Update identity, visibility, or resolution was invalid");
        return false;
    }
    if (LatestAccepted.IsSet())
    {
        if (Update.ModelGeneration < LatestAccepted->ModelGeneration
            || Update.ViewportSequence < LatestAccepted->ViewportSequence)
        {
            OutError = TEXT("viewport State Update was stale");
            return false;
        }
        if (Update.ViewportSequence == LatestAccepted->ViewportSequence)
        {
            if (!(Update == LatestAccepted.GetValue()))
            {
                OutError = TEXT("viewport State Update changed within one sequence");
                return false;
            }
            // A settled state may have been accepted while its convergence
            // generation was still being applied. Keep an identical retry
            // consumable so recovery can re-evaluate that gate afterward.
            Pending = Update;
            return true;
        }
    }
    LatestAccepted = Update;
    Pending = Update;
    OutError.Reset();
    return true;
}

bool FSh3dViewportStateInbox::ConsumeNewest(FSh3dViewportStateUpdate& OutUpdate)
{
    FScopeLock Lock(&Mutex);
    if (!Pending.IsSet())
    {
        return false;
    }
    OutUpdate = MoveTemp(Pending.GetValue());
    Pending.Reset();
    return true;
}

namespace Sh3dCameraAuthority
{
bool MayPublishFeedback(ESh3dCameraFeedbackMode Mode)
{
    return Mode == ESh3dCameraFeedbackMode::StandaloneDiagnostic;
}
}

bool FSh3dLightDescriptor::operator==(const FSh3dLightDescriptor& Other) const
{
    return LightId == Other.LightId
        && Kind == Other.Kind
        && OwnerId == Other.OwnerId
        && ColorLinear == Other.ColorLinear
        && PositionCm == Other.PositionCm
        && Direction == Other.Direction
        && SourceRadiusCm == Other.SourceRadiusCm
        && AttenuationRadiusCm == Other.AttenuationRadiusCm
        && Intensity == Other.Intensity
        && bVisible == Other.bVisible;
}

namespace
{
bool IsFiniteColor(const FLinearColor& Color)
{
    return FMath::IsFinite(Color.R)
        && FMath::IsFinite(Color.G)
        && FMath::IsFinite(Color.B)
        && FMath::IsFinite(Color.A);
}

bool IsValidLight(const FSh3dLightDescriptor& Light)
{
    if (Light.LightId.IsEmpty()
        || Light.LightId.TrimStartAndEnd() != Light.LightId
        || !IsFiniteColor(Light.ColorLinear)
        || !FMath::IsFinite(Light.Intensity)
        || Light.Intensity < 0.0f
        || (Light.PositionCm.IsSet() && Light.PositionCm->ContainsNaN())
        || (Light.Direction.IsSet() && Light.Direction->ContainsNaN())
        || (Light.SourceRadiusCm.IsSet()
            && (!FMath::IsFinite(Light.SourceRadiusCm.GetValue())
                || Light.SourceRadiusCm.GetValue() < 0.0f))
        || (Light.AttenuationRadiusCm.IsSet()
            && (!FMath::IsFinite(Light.AttenuationRadiusCm.GetValue())
                || Light.AttenuationRadiusCm.GetValue() < 0.0f)))
    {
        return false;
    }
    return true;
}

bool IsValidEnvironment(const FSh3dEnvironmentState& Environment)
{
    FString VegetationError;
    return IsFiniteColor(Environment.GroundColorLinear)
        && (!Environment.RealisticSky.IsSet() || Environment.RealisticSky->IsValid())
        && IsFiniteColor(Environment.SkyColorLinear)
        && IsFiniteColor(Environment.LightColorLinear)
        && FMath::IsFinite(Environment.WallsAlpha)
        && Environment.WallsAlpha >= 0.0f
        && Environment.WallsAlpha <= 1.0f
        && !Environment.DrawingMode.IsEmpty()
        && Sh3dSurroundingsVegetation::Validate(Environment.SurroundingsVegetationInstances, VegetationError);
}
}

bool FSh3dLightStateStore::Configure(
    const TArray<FSh3dLightDescriptor>& InLights,
    FString& OutError)
{
    FScopeLock Lock(&Mutex);
    TMap<FString, FSh3dLightDescriptor> Staged;
    for (const FSh3dLightDescriptor& Light : InLights)
    {
        if (!IsValidLight(Light) || Staged.Contains(Light.LightId))
        {
            OutError = TEXT("complete scene contained an invalid or duplicate stable light");
            return false;
        }
        Staged.Add(Light.LightId, Light);
    }
    Lights = MoveTemp(Staged);
    LastLightSequence = 0;
    OutError.Reset();
    return true;
}

bool FSh3dLightStateStore::ApplyUpdate(
    uint64 LightSequence,
    const TArray<FSh3dLightDescriptor>& UpsertedLights,
    const TArray<FString>& DeletedLightIds,
    const TArray<FString>& RetainedLightIds,
    FString& OutError)
{
    FScopeLock Lock(&Mutex);
    if (LightSequence == 0 || LightSequence <= LastLightSequence)
    {
        OutError = TEXT("Light State Update sequence was stale or reused");
        return false;
    }
    TMap<FString, FSh3dLightDescriptor> Staged = Lights;
    TSet<FString> ChangedIds;
    for (const FSh3dLightDescriptor& Light : UpsertedLights)
    {
        if (!IsValidLight(Light)
            || ChangedIds.Contains(Light.LightId))
        {
            OutError = TEXT("Light State Update contained an invalid, duplicate, or re-owned light");
            return false;
        }
        ChangedIds.Add(Light.LightId);
        Staged.Add(Light.LightId, Light);
    }
    TSet<FString> DeletedIds;
    for (const FString& LightId : DeletedLightIds)
    {
        if (!Lights.Contains(LightId)
            || DeletedIds.Contains(LightId)
            || ChangedIds.Contains(LightId))
        {
            OutError = TEXT("Light State Update deletion was unknown, duplicate, or also upserted");
            return false;
        }
        DeletedIds.Add(LightId);
        Staged.Remove(LightId);
    }
    TSet<FString> RetainedIds;
    for (const FString& LightId : RetainedLightIds)
    {
        if (!Lights.Contains(LightId)
            || RetainedIds.Contains(LightId)
            || ChangedIds.Contains(LightId)
            || DeletedIds.Contains(LightId))
        {
            OutError = TEXT("Light State Update retained set was invalid or overlapped changes");
            return false;
        }
        RetainedIds.Add(LightId);
    }
    for (const TPair<FString, FSh3dLightDescriptor>& Existing : Lights)
    {
        if (!ChangedIds.Contains(Existing.Key)
            && !DeletedIds.Contains(Existing.Key)
            && !RetainedIds.Contains(Existing.Key))
        {
            OutError = TEXT("Light State Update omitted an existing light from its retained set");
            return false;
        }
    }
    Lights = MoveTemp(Staged);
    LastLightSequence = LightSequence;
    OutError.Reset();
    return true;
}

bool FSh3dLightStateStore::Find(
    const FString& LightId,
    FSh3dLightDescriptor& OutLight) const
{
    FScopeLock Lock(&Mutex);
    if (const FSh3dLightDescriptor* Light = Lights.Find(LightId))
    {
        OutLight = *Light;
        return true;
    }
    return false;
}

void FSh3dLightStateStore::Reset()
{
    FScopeLock Lock(&Mutex);
    Lights.Reset();
    LastLightSequence = 0;
}

bool FSh3dEnvironmentState::operator==(const FSh3dEnvironmentState& Other) const
{
    return GroundColorLinear == Other.GroundColorLinear
        && RealisticSky == Other.RealisticSky
        && SkyColorLinear == Other.SkyColorLinear
        && LightColorLinear == Other.LightColorLinear
        && DrawingMode == Other.DrawingMode
        && WallsAlpha == Other.WallsAlpha
        && bTerrainPresented == Other.bTerrainPresented
        && bHideSurroundings == Other.bHideSurroundings
        && SurroundingsVegetationInstances == Other.SurroundingsVegetationInstances;
}

bool FSh3dEnvironmentStateStore::Configure(
    const FSh3dEnvironmentState& InEnvironment,
    FString& OutError)
{
    FScopeLock Lock(&Mutex);
    if (!IsValidEnvironment(InEnvironment))
    {
        OutError = TEXT("complete scene contained an invalid environment state");
        return false;
    }
    Environment = InEnvironment;
    LastEnvironmentSequence = 0;
    bConfigured = true;
    OutError.Reset();
    return true;
}

bool FSh3dEnvironmentStateStore::ApplyUpdate(
    uint64 EnvironmentSequence,
    const FSh3dEnvironmentState& InEnvironment,
    const TArray<ESh3dEnvironmentResource>& ChangedResources,
    const TArray<ESh3dEnvironmentResource>& RetainedResources,
    FString& OutError)
{
    FScopeLock Lock(&Mutex);
    if (!bConfigured
        || EnvironmentSequence == 0
        || EnvironmentSequence <= LastEnvironmentSequence
        || !IsValidEnvironment(InEnvironment))
    {
        OutError = TEXT("Environment State Update was unavailable, stale, or invalid");
        return false;
    }
    if (Environment.bTerrainPresented != InEnvironment.bTerrainPresented
        || Environment.bHideSurroundings != InEnvironment.bHideSurroundings
        || Environment.SurroundingsVegetationInstances != InEnvironment.SurroundingsVegetationInstances)
    {
        OutError = TEXT("terrain or surroundings placement requires a complete geometry publication");
        return false;
    }
    TSet<uint8> Changed;
    TSet<uint8> Retained;
    for (ESh3dEnvironmentResource Resource : ChangedResources)
    {
        const uint8 Value = static_cast<uint8>(Resource);
        if (Changed.Contains(Value))
        {
            OutError = TEXT("Environment State Update repeated a changed resource");
            return false;
        }
        Changed.Add(Value);
    }
    for (ESh3dEnvironmentResource Resource : RetainedResources)
    {
        const uint8 Value = static_cast<uint8>(Resource);
        if (Retained.Contains(Value) || Changed.Contains(Value))
        {
            OutError = TEXT("Environment State Update repeated or overlapped a retained resource");
            return false;
        }
        Retained.Add(Value);
    }
    const auto ValidateScope = [&Changed, &Retained](
        ESh3dEnvironmentResource Resource,
        bool bValueChanged)
    {
        const uint8 Value = static_cast<uint8>(Resource);
        return bValueChanged ? Changed.Contains(Value) : Retained.Contains(Value);
    };
    if (!ValidateScope(
            ESh3dEnvironmentResource::Ground,
            Environment.GroundColorLinear != InEnvironment.GroundColorLinear)
        || !ValidateScope(
            ESh3dEnvironmentResource::Sky,
            Environment.SkyColorLinear != InEnvironment.SkyColorLinear
                || Environment.RealisticSky != InEnvironment.RealisticSky)
        || !ValidateScope(
            ESh3dEnvironmentResource::AmbientLighting,
            Environment.LightColorLinear != InEnvironment.LightColorLinear)
        || !ValidateScope(
            ESh3dEnvironmentResource::Walls,
            Environment.WallsAlpha != InEnvironment.WallsAlpha)
        || !ValidateScope(
            ESh3dEnvironmentResource::DrawingMode,
            Environment.DrawingMode != InEnvironment.DrawingMode)
        || Changed.Num() + Retained.Num() != 5)
    {
        OutError = TEXT("Environment State Update resource lists did not match its changed fields");
        return false;
    }
    Environment = InEnvironment;
    LastEnvironmentSequence = EnvironmentSequence;
    OutError.Reset();
    return true;
}

bool FSh3dEnvironmentStateStore::Find(FSh3dEnvironmentState& OutEnvironment) const
{
    FScopeLock Lock(&Mutex);
    if (!bConfigured)
    {
        return false;
    }
    OutEnvironment = Environment;
    return true;
}

void FSh3dEnvironmentStateStore::Reset()
{
    FScopeLock Lock(&Mutex);
    Environment = FSh3dEnvironmentState();
    LastEnvironmentSequence = 0;
    bConfigured = false;
}

FTransform FSh3dSceneObjectTransform::ToTransform() const
{
    return FTransform(Rotation, TranslationCm, Scale);
}

bool FSh3dSceneObjectTransform::operator==(const FSh3dSceneObjectTransform& Other) const
{
    return TranslationCm == Other.TranslationCm
        && Rotation == Other.Rotation
        && Scale == Other.Scale;
}

bool FSh3dSceneObjectDescriptor::operator==(const FSh3dSceneObjectDescriptor& Other) const
{
    return SceneObjectId == Other.SceneObjectId
        && VisualAssetId == Other.VisualAssetId
        && Transform == Other.Transform
        && bVisible == Other.bVisible;
}

bool FSh3dPublicationIdentity::operator==(const FSh3dPublicationIdentity& Other) const
{
    return ModelGeneration == Other.ModelGeneration
        && PublicationSha256 == Other.PublicationSha256;
}

bool FSh3dMaterialShaderFamily::operator==(const FSh3dMaterialShaderFamily& Other) const
{
    return AlphaMode == Other.AlphaMode
        && bTwoSided == Other.bTwoSided
        && bCastsShadow == Other.bCastsShadow
        && bThinTranslucent == Other.bThinTranslucent
        && OpticalSurface == Other.OpticalSurface;
}

bool FSh3dMaterialState::operator==(const FSh3dMaterialState& Other) const
{
    return BaseColorLinear == Other.BaseColorLinear
        && bHasEmissiveColorLinear == Other.bHasEmissiveColorLinear
        && (!bHasEmissiveColorLinear || EmissiveColorLinear == Other.EmissiveColorLinear)
        && Roughness == Other.Roughness
        && Specular == Other.Specular
        && Metallic == Other.Metallic
        && Opacity == Other.Opacity
        && bHasIndexOfRefraction == Other.bHasIndexOfRefraction
        && (!bHasIndexOfRefraction || IndexOfRefraction == Other.IndexOfRefraction)
        && TextureAssetId == Other.TextureAssetId
        && TechnicalTextureAssetIds.OrderIndependentCompareEqual(Other.TechnicalTextureAssetIds)
        && bMetallicRoughnessPacked == Other.bMetallicRoughnessPacked;
}

bool FSh3dMaterialBindingDescriptor::operator==(
    const FSh3dMaterialBindingDescriptor& Other) const
{
    return MaterialBindingId == Other.MaterialBindingId
        && SceneObjectId == Other.SceneObjectId
        && SectionIndex == Other.SectionIndex
        && Family == Other.Family
        && State == Other.State;
}

namespace Sh3dMaterialRuntime
{
bool TexturesAvailable(const FSh3dMaterialState& State, const TSet<FString>& Available)
{
    if (!State.TextureAssetId.IsEmpty() && !Available.Contains(State.TextureAssetId)) return false;
    for (const auto& Entry : State.TechnicalTextureAssetIds)
    {
        if (!Available.Contains(Entry.Value)) return false;
    }
    return true;
}
FString PrecompiledFamilyAssetPath(const FSh3dMaterialShaderFamily& Family)
{
    if (Family.OpticalSurface == ESh3dOpticalSurface::Solid)
    {
        return Family.bTwoSided
            ? TEXT("/Game/Materials/M_SH3D_OpticalSolidTranslucentTwoSided.M_SH3D_OpticalSolidTranslucentTwoSided")
            : TEXT("/Game/Materials/M_SH3D_OpticalSolidTranslucent.M_SH3D_OpticalSolidTranslucent");
    }
    if (Family.OpticalSurface == ESh3dOpticalSurface::Thin)
    {
        return Family.bTwoSided
            ? TEXT("/Game/Materials/M_SH3D_OpticalThinTranslucentTwoSided.M_SH3D_OpticalThinTranslucentTwoSided")
            : TEXT("/Game/Materials/M_SH3D_OpticalThinTranslucent.M_SH3D_OpticalThinTranslucent");
    }
    switch (Family.AlphaMode)
    {
    case ESh3dMaterialAlphaMode::Masked:
        return Family.bTwoSided
            ? TEXT("/Game/Materials/M_SH3D_MaskedTwoSided.M_SH3D_MaskedTwoSided")
            : TEXT("/Game/Materials/M_SH3D_Masked.M_SH3D_Masked");
    case ESh3dMaterialAlphaMode::Translucent:
        if (Family.bThinTranslucent)
        {
            return Family.bTwoSided
                ? TEXT("/Game/Materials/M_SH3D_ThinTranslucentTwoSided.M_SH3D_ThinTranslucentTwoSided")
                : TEXT("/Game/Materials/M_SH3D_ThinTranslucent.M_SH3D_ThinTranslucent");
        }
        return Family.bTwoSided
            ? TEXT("/Game/Materials/M_SH3D_TranslucentTwoSided.M_SH3D_TranslucentTwoSided")
            : TEXT("/Game/Materials/M_SH3D_Translucent.M_SH3D_Translucent");
    default:
        return Family.bTwoSided
            ? TEXT("/Game/Materials/M_SH3D_OpaqueTwoSided.M_SH3D_OpaqueTwoSided")
            : TEXT("/Game/Materials/M_SH3D_Opaque.M_SH3D_Opaque");
    }
}

bool ParseEmissionIntent(const FJsonObject& Object, FSh3dMaterialState& State)
{
    State.bHasEmissiveColorLinear = false;
    State.EmissiveColorLinear = FLinearColor::Black;
    const TSharedPtr<FJsonValue>* Value = Object.Values.Find(TEXT("emissive_color_linear"));
    if (!Value) return true;
    if (!Value->IsValid()) return false;
    if ((*Value)->Type == EJson::Null) return true;
    const TArray<TSharedPtr<FJsonValue>>* Color = nullptr;
    if (!Object.TryGetArrayField(TEXT("emissive_color_linear"), Color) || !Color || Color->Num() != 3)
        return false;
    double Components[3] = {};
    for (int32 Index = 0; Index < 3; ++Index)
    {
        if (!(*Color)[Index].IsValid() || (*Color)[Index]->Type != EJson::Number
            || !(*Color)[Index]->TryGetNumber(Components[Index])
            || !FMath::IsFinite(Components[Index]) || Components[Index] < 0.0
            || !FMath::IsFinite(static_cast<float>(Components[Index])))
            return false;
    }
    State.EmissiveColorLinear = FLinearColor(static_cast<float>(Components[0]),
        static_cast<float>(Components[1]), static_cast<float>(Components[2]));
    State.bHasEmissiveColorLinear = true;
    return true;
}

bool IsValidState(const FSh3dMaterialState& State)
{
    return FMath::IsFinite(State.BaseColorLinear.R)
        && FMath::IsFinite(State.BaseColorLinear.G)
        && FMath::IsFinite(State.BaseColorLinear.B)
        && FMath::IsFinite(State.BaseColorLinear.A)
        && (!State.bHasEmissiveColorLinear
            || (FMath::IsFinite(State.EmissiveColorLinear.R)
                && FMath::IsFinite(State.EmissiveColorLinear.G)
                && FMath::IsFinite(State.EmissiveColorLinear.B)
                && FMath::IsFinite(State.EmissiveColorLinear.A)
                && State.EmissiveColorLinear.R >= 0.0f
                && State.EmissiveColorLinear.G >= 0.0f
                && State.EmissiveColorLinear.B >= 0.0f))
        && FMath::IsFinite(State.Roughness)
        && FMath::IsFinite(State.Specular)
        && FMath::IsFinite(State.Metallic)
        && FMath::IsFinite(State.Opacity)
        && State.Opacity >= 0.0f && State.Opacity <= 1.0f
        && (!State.bHasIndexOfRefraction
            || (FMath::IsFinite(State.IndexOfRefraction)
                && State.IndexOfRefraction >= 1.0f && State.IndexOfRefraction <= 3.0f))
        && (State.TextureAssetId.IsEmpty()
            || Sh3dLiveBridgeProtocol::IsLowerHex(State.TextureAssetId, 64));
}

bool ParseOpticalFamily(const FJsonObject& Object, FSh3dMaterialShaderFamily& Family)
{
    Family.OpticalSurface = ESh3dOpticalSurface::None;
    const TSharedPtr<FJsonValue>* Value = Object.Values.Find(TEXT("optical_surface"));
    if (!Value) return true;
    if (!Value->IsValid()) return false;
    if ((*Value)->Type == EJson::Null) return true;
    FString Mode;
    if (!Object.TryGetStringField(TEXT("optical_surface"), Mode)) return false;
    if (Mode == TEXT("thin")) Family.OpticalSurface = ESh3dOpticalSurface::Thin;
    else if (Mode == TEXT("solid")) Family.OpticalSurface = ESh3dOpticalSurface::Solid;
    else return false;
    return Family.AlphaMode == ESh3dMaterialAlphaMode::Translucent
        && Family.bThinTranslucent == (Family.OpticalSurface == ESh3dOpticalSurface::Thin);
}

bool ParseOpticalState(const FJsonObject& Object, FSh3dMaterialState& State)
{
    State.bHasIndexOfRefraction = false;
    State.IndexOfRefraction = 1.0f;
    const TSharedPtr<FJsonValue>* Field = Object.Values.Find(TEXT("index_of_refraction"));
    if (!Field) return true;
    if (!Field->IsValid()) return false;
    if ((*Field)->Type == EJson::Null) return true;
    double Value = 0.0;
    if (!Object.TryGetNumberField(TEXT("index_of_refraction"), Value)
        || !FMath::IsFinite(Value) || Value < 1.0 || Value > 3.0) return false;
    State.bHasIndexOfRefraction = true;
    State.IndexOfRefraction = static_cast<float>(Value);
    return true;
}

bool ParseOpticalCompatibility(
    const FJsonObject& Object,
    FSh3dMaterialShaderFamily& Family,
    FSh3dMaterialState& State)
{
    Family.OpticalSurface = ESh3dOpticalSurface::None;
    State.bHasIndexOfRefraction = false;
    State.IndexOfRefraction = 1.0f;
    const TSharedPtr<FJsonValue>* Value = Object.Values.Find(TEXT("optical_surface"));
    if (!Value) return true;
    if (!Value->IsValid()) return false;
    if ((*Value)->Type == EJson::Null) return true;
    if ((*Value)->Type != EJson::Object) return false;
    const TSharedPtr<FJsonObject> Optical = (*Value)->AsObject();
    FString Mode;
    double Opacity = 0.0;
    if (!Optical.IsValid() || !Optical->TryGetStringField(TEXT("mode"), Mode)
        || !Object.TryGetNumberField(TEXT("opacity"), Opacity)) return false;
    FJsonObject TypedFamily;
    TypedFamily.SetStringField(TEXT("optical_surface"), Mode);
    if (!ParseOpticalFamily(TypedFamily, Family) || !ParseOpticalState(*Optical, State)) return false;
    State.Opacity = static_cast<float>(Opacity);
    FSh3dMaterialBindingDescriptor Binding;
    Binding.Family = Family;
    Binding.State = State;
    return IsValidBinding(Binding);
}

bool IsValidBinding(const FSh3dMaterialBindingDescriptor& Binding)
{
    const bool bExplicitOptics = Binding.Family.OpticalSurface != ESh3dOpticalSurface::None;
    return IsValidState(Binding.State)
        && (!Binding.Family.bThinTranslucent
            || Binding.Family.AlphaMode == ESh3dMaterialAlphaMode::Translucent)
        && (Binding.Family.AlphaMode == ESh3dMaterialAlphaMode::Translucent
            || Binding.State.Opacity >= 0.999f)
        && Binding.State.bHasIndexOfRefraction == bExplicitOptics
        && (!bExplicitOptics
            || (Binding.Family.AlphaMode == ESh3dMaterialAlphaMode::Translucent
                && Binding.State.Opacity > 0.0f && Binding.State.Opacity < 0.999f
                && Binding.Family.bThinTranslucent
                    == (Binding.Family.OpticalSurface == ESh3dOpticalSurface::Thin)));
}

void ApplyState(
    UMaterialInstanceDynamic& Material,
    const FSh3dMaterialState& State,
    UTexture* Texture)
{
    Material.SetVectorParameterValue(TEXT("BaseColor"), State.BaseColorLinear);
    Material.SetVectorParameterValue(TEXT("EmissiveColor"),
        State.bHasEmissiveColorLinear ? State.EmissiveColorLinear : FLinearColor::Black);
    Material.SetVectorParameterValue(TEXT("EmissiveTextureMultiplier"),
        State.bHasEmissiveColorLinear ? State.EmissiveColorLinear : FLinearColor::White);
    Material.SetScalarParameterValue(TEXT("Roughness"), State.Roughness);
    Material.SetScalarParameterValue(TEXT("Specular"), State.Specular);
    Material.SetScalarParameterValue(TEXT("Metallic"), State.Metallic);
    Material.SetScalarParameterValue(TEXT("Opacity"), State.Opacity);
    if (State.bHasIndexOfRefraction)
    {
        Material.SetScalarParameterValue(TEXT("IndexOfRefraction"), State.IndexOfRefraction);
    }
    Material.SetTextureParameterValue(TEXT("BaseColorTexture"), Texture);
    Material.SetScalarParameterValue(TEXT("UseBaseColorTexture"), Texture ? 1.0f : 0.0f);
}
}

namespace Sh3dEnvironmentRuntime
{
FString DrawingModeMaterialPath()
{
    return TEXT("/Engine/EngineDebugMaterials/WireframeMaterial.WireframeMaterial");
}

FSh3dMaterialShaderFamily WallFamily(
    const FSh3dMaterialShaderFamily& BaseFamily,
    const FSh3dEnvironmentState& Environment)
{
    FSh3dMaterialShaderFamily Result = BaseFamily;
    if (Environment.WallsAlpha > 0.001f)
    {
        Result.AlphaMode = ESh3dMaterialAlphaMode::Translucent;
        Result.bCastsShadow = false;
    }
    return Result;
}

void ApplyWallParameters(
    UMaterialInstanceDynamic& Material,
    const FSh3dEnvironmentState& Environment)
{
    Material.SetScalarParameterValue(TEXT("Opacity"), 1.0f - Environment.WallsAlpha);
    const float DrawingMode = Environment.DrawingMode == TEXT("outline")
        ? 1.0f
        : Environment.DrawingMode == TEXT("fill-and-outline") ? 2.0f : 0.0f;
    Material.SetScalarParameterValue(TEXT("DrawingMode"), DrawingMode);
}

void ApplyGroundParameters(
    UMaterialInstanceDynamic& GroundMaterial,
    USkyLightComponent& SkyLight,
    const FSh3dEnvironmentState& Environment)
{
    GroundMaterial.SetVectorParameterValue(TEXT("BaseColor"), Environment.GroundColorLinear);
    SkyLight.bLowerHemisphereIsBlack = false;
    SkyLight.LowerHemisphereColor = Environment.GroundColorLinear * 0.5f;
}

void ApplySunParameters(
    UDirectionalLightComponent& SunLight,
    USkyLightComponent* SkyLight,
    const FSh3dCameraSunState& Sun,
    bool bPhysicalDaylight,
    bool bLinearSunColorTrial)
{
    const FVector DirectionToSun = Sun.Direction.GetSafeNormal();
    SunLight.SetWorldRotation((-DirectionToSun).Rotation());
    // Opt-in photometric control: Epic's atmosphere calibration uses 120 klux
    // normal to the solar direction. Exposure must use the matching EV range.
    SunLight.SetIntensity(Sun.bDaylight ? (bPhysicalDaylight ? 120000.0f : 8.0f) : 0.02f);
    if (bPhysicalDaylight || bLinearSunColorTrial)
    {
        // CameraSunState already supplies the atmospheric RGB chromaticity.
        SunLight.SetUseTemperature(false);
    }
    const float Maximum = FMath::Max3(
        Sun.ColorLinear.R,
        Sun.ColorLinear.G,
        Sun.ColorLinear.B);
    const FLinearColor Normalized = Maximum > UE_SMALL_NUMBER
        ? FLinearColor(
            Sun.ColorLinear.R / Maximum,
            Sun.ColorLinear.G / Maximum,
            Sun.ColorLinear.B / Maximum)
        : FLinearColor::White;
    SunLight.SetLightColor(Normalized);
    if (SkyLight)
    {
        SkyLight->RecaptureSky();
    }
}

void ApplyDrawingMode(
    UMeshComponent& Component,
    int32 MaterialSlot,
    UMaterialInterface& BaseMaterial,
    UMaterialInterface& WireframeMaterial,
    const FString& DrawingMode)
{
    const bool bOutlineOnly = DrawingMode == TEXT("outline");
    const bool bFillAndOutline = DrawingMode == TEXT("fill-and-outline");
    Component.SetMaterial(
        MaterialSlot,
        bOutlineOnly ? &WireframeMaterial : &BaseMaterial);
    Component.SetOverlayMaterial(bFillAndOutline ? &WireframeMaterial : nullptr);
}
}

namespace
{
bool StageMaterialChanges(
    const TMap<FString, FSh3dMaterialBindingDescriptor>& Current,
    const TArray<FSh3dMaterialBindingDescriptor>& ChangedBindings,
    const TSet<FString>& AvailableTextureAssetIds,
    bool bRequireSameFamily,
    TMap<FString, FSh3dMaterialBindingDescriptor>& OutStaged,
    FString& OutError)
{
    OutStaged = Current;
    TSet<FString> ChangedIds;
    for (const FSh3dMaterialBindingDescriptor& Changed : ChangedBindings)
    {
        if (!Sh3dMaterialRuntime::TexturesAvailable(Changed.State, AvailableTextureAssetIds))
        {
            OutError = TEXT("Material update referenced unavailable PBR textures");
            return false;
        }
        const FSh3dMaterialBindingDescriptor* Previous = Current.Find(Changed.MaterialBindingId);
        if ((bRequireSameFamily && !Previous)
            || ChangedIds.Contains(Changed.MaterialBindingId)
            || (Previous && Previous->SceneObjectId != Changed.SceneObjectId)
            || (Previous && Previous->SectionIndex != Changed.SectionIndex)
            || (bRequireSameFamily && Previous && !(Previous->Family == Changed.Family))
            || !IsValidMaterialBindingState(Changed)
            || (!Changed.State.TextureAssetId.IsEmpty()
                && !AvailableTextureAssetIds.Contains(Changed.State.TextureAssetId)))
        {
            OutError = TEXT("Material update referenced an unknown binding, changed its fixed ownership, family, or texture, or contained invalid state");
            return false;
        }
        ChangedIds.Add(Changed.MaterialBindingId);
        OutStaged.Add(Changed.MaterialBindingId, Changed);
    }
    OutError.Reset();
    return true;
}
}

bool FSh3dMaterialStateStore::Register(
    const FSh3dMaterialBindingDescriptor& Binding,
    FString& OutError)
{
    FScopeLock Lock(&Mutex);
    if (!Sh3dLiveBridgeProtocol::IsLowerHex(Binding.MaterialBindingId, 64)
        || Binding.SceneObjectId.IsEmpty()
        || !IsValidMaterialBindingState(Binding)
        || Bindings.Contains(Binding.MaterialBindingId))
    {
        OutError = TEXT("Material Binding was invalid or duplicated");
        return false;
    }
    Bindings.Add(Binding.MaterialBindingId, Binding);
    OutError.Reset();
    return true;
}

bool FSh3dMaterialStateStore::ApplyStateUpdate(
    uint64 MaterialSequence,
    const TArray<FSh3dMaterialBindingDescriptor>& ChangedBindings,
    const TSet<FString>& CachedTextureAssetIds,
    FString& OutError)
{
    FScopeLock Lock(&Mutex);
    if (MaterialSequence == 0 || MaterialSequence <= LastMaterialSequence)
    {
        OutError = TEXT("Material State Update sequence was stale or reused");
        return false;
    }
    TMap<FString, FSh3dMaterialBindingDescriptor> Staged;
    if (!StageMaterialChanges(
            Bindings,
            ChangedBindings,
            CachedTextureAssetIds,
            true,
            Staged,
            OutError))
    {
        return false;
    }
    Bindings = MoveTemp(Staged);
    LastMaterialSequence = MaterialSequence;
    return true;
}

bool FSh3dMaterialStateStore::ValidateGeometryUpdate(
    const TArray<FSh3dMaterialBindingDescriptor>& ChangedBindings,
    const TSet<FString>& AvailableTextureAssetIds,
    FString& OutError) const
{
    FScopeLock Lock(&Mutex);
    TMap<FString, FSh3dMaterialBindingDescriptor> Staged;
    return StageMaterialChanges(
        Bindings,
        ChangedBindings,
        AvailableTextureAssetIds,
        false,
        Staged,
        OutError);
}

bool FSh3dMaterialStateStore::ApplyGeometryUpdate(
    const TArray<FSh3dMaterialBindingDescriptor>& ChangedBindings,
    const TSet<FString>& AvailableTextureAssetIds,
    const TArray<FString>& DeletedSceneObjectIds,
    FString& OutError)
{
    FScopeLock Lock(&Mutex);
    TMap<FString, FSh3dMaterialBindingDescriptor> Staged;
    if (!StageMaterialChanges(
            Bindings,
            ChangedBindings,
            AvailableTextureAssetIds,
            false,
            Staged,
            OutError))
    {
        return false;
    }
    for (auto Iterator = Staged.CreateIterator(); Iterator; ++Iterator)
    {
        if (DeletedSceneObjectIds.Contains(Iterator.Value().SceneObjectId))
        {
            Iterator.RemoveCurrent();
        }
    }
    Bindings = MoveTemp(Staged);
    return true;
}

bool FSh3dMaterialStateStore::Find(
    const FString& MaterialBindingId,
    FSh3dMaterialBindingDescriptor& OutBinding) const
{
    FScopeLock Lock(&Mutex);
    if (const FSh3dMaterialBindingDescriptor* Binding = Bindings.Find(MaterialBindingId))
    {
        OutBinding = *Binding;
        return true;
    }
    return false;
}

void FSh3dMaterialStateStore::FindForSceneObject(
    const FString& SceneObjectId,
    TArray<FSh3dMaterialBindingDescriptor>& OutBindings) const
{
    FScopeLock Lock(&Mutex);
    OutBindings.Reset();
    for (const TPair<FString, FSh3dMaterialBindingDescriptor>& Entry : Bindings)
    {
        if (Entry.Value.SceneObjectId == SceneObjectId)
        {
            OutBindings.Add(Entry.Value);
        }
    }
}

void FSh3dMaterialStateStore::Reset()
{
    FScopeLock Lock(&Mutex);
    Bindings.Reset();
    LastMaterialSequence = 0;
}

bool FSh3dSceneInteractionState::operator==(const FSh3dSceneInteractionState& Other) const
{
    return HoveredSceneObjectId == Other.HoveredSceneObjectId
        && SelectedSceneObjectIds == Other.SelectedSceneObjectIds
        && HighlightedSceneObjectIds == Other.HighlightedSceneObjectIds;
}

namespace
{
bool SceneObjectStateIsValid(const FSh3dSceneObjectDescriptor& SceneObject)
{
    return !SceneObject.SceneObjectId.IsEmpty()
        && Sh3dLiveBridgeProtocol::IsLowerHex(SceneObject.VisualAssetId, 64)
        && !SceneObject.Transform.TranslationCm.ContainsNaN()
        && !SceneObject.Transform.Rotation.ContainsNaN()
        && SceneObject.Transform.Rotation.IsNormalized()
        && !SceneObject.Transform.Scale.ContainsNaN()
        && !SceneObject.Transform.Scale.IsNearlyZero();
}

bool ExpandRenderableLeaves(
    const FString& Identity,
    bool,
    const TMap<FString, FSh3dSceneObjectRuntimeState>& States,
    const TMap<FString, FSh3dSceneObjectGroupDescriptor>& Groups,
    TSet<FString>& OutLeaves)
{
    if (const FSh3dSceneObjectRuntimeState* State = States.Find(Identity))
    {
        if (State->SceneObject.bVisible)
        {
            OutLeaves.Add(Identity);
        }
        return true;
    }
    const FSh3dSceneObjectGroupDescriptor* Group = Groups.Find(Identity);
    if (!Group)
    {
        return false;
    }
    for (const FString& Child : Group->ChildSceneObjectIds)
    {
        if (!ExpandRenderableLeaves(Child, true, States, Groups, OutLeaves))
        {
            return false;
        }
    }
    return true;
}

bool IsEffectivelyVisibleLeaf(
    const FString& Identity,
    const TMap<FString, FSh3dSceneObjectRuntimeState>& States,
    const TMap<FString, FSh3dSceneObjectGroupDescriptor>&)
{
    const FSh3dSceneObjectRuntimeState* State = States.Find(Identity);
    if (!State || !State->SceneObject.bVisible)
    {
        return false;
    }
    return true;
}

bool ApplyInteractionState(
    const FSh3dSceneInteractionState& Interaction,
    TMap<FString, FSh3dSceneObjectRuntimeState>& States,
    const TMap<FString, FSh3dSceneObjectGroupDescriptor>& Groups,
    FString& OutError)
{
    TSet<FString> SelectedLeaves;
    TSet<FString> SelectedRoots;
    for (const FString& Selected : Interaction.SelectedSceneObjectIds)
    {
        if (Selected.IsEmpty() || SelectedRoots.Contains(Selected)
            || !ExpandRenderableLeaves(Selected, true, States, Groups, SelectedLeaves))
        {
            OutError = TEXT("interaction selected an unknown or duplicate Scene Object identity");
            return false;
        }
        SelectedRoots.Add(Selected);
    }
    TSet<FString> HighlightedLeaves;
    for (const FString& Highlighted : Interaction.HighlightedSceneObjectIds)
    {
        if (!States.Contains(Highlighted) || HighlightedLeaves.Contains(Highlighted)
            || !IsEffectivelyVisibleLeaf(Highlighted, States, Groups))
        {
            OutError = TEXT("interaction highlighted an unknown, hidden, or duplicate leaf");
            return false;
        }
        HighlightedLeaves.Add(Highlighted);
    }
    if (SelectedLeaves.Num() != HighlightedLeaves.Num())
    {
        OutError = TEXT("host-expanded highlights did not match selected descendants");
        return false;
    }
    for (const FString& SelectedLeaf : SelectedLeaves)
    {
        if (!HighlightedLeaves.Contains(SelectedLeaf))
        {
            OutError = TEXT("host-expanded highlights did not match selected descendants");
            return false;
        }
    }
    if (!Interaction.HoveredSceneObjectId.IsEmpty()
        && !IsEffectivelyVisibleLeaf(Interaction.HoveredSceneObjectId, States, Groups))
    {
        OutError = TEXT("interaction hovered an unknown or hidden leaf");
        return false;
    }
    for (TPair<FString, FSh3dSceneObjectRuntimeState>& Entry : States)
    {
        Entry.Value.bSelected = HighlightedLeaves.Contains(Entry.Key);
        Entry.Value.bHovered = !Entry.Value.bSelected
            && Entry.Key == Interaction.HoveredSceneObjectId;
    }
    return true;
}
}

bool FSh3dSceneObjectStateStore::Register(
    const FSh3dSceneObjectDescriptor& SceneObject,
    const FString& GeometryRevision,
    uint64 StaticMeshResourceBuilds,
    uint64 MaterialResourceBuilds,
    uint64 RayTracingGeometryBuilds,
    FString& OutError)
{
    if (!SceneObjectStateIsValid(SceneObject)
        || !Sh3dLiveBridgeProtocol::IsLowerHex(GeometryRevision, 64))
    {
        OutError = TEXT("Scene Object identity, Visual Asset, geometry revision, or transform was invalid");
        return false;
    }
    FScopeLock Lock(&Mutex);
    if (States.Contains(SceneObject.SceneObjectId) || Groups.Contains(SceneObject.SceneObjectId))
    {
        OutError = TEXT("Scene Object identity was duplicated");
        return false;
    }
    FSh3dSceneObjectRuntimeState State;
    State.SceneObject = SceneObject;
    State.GeometryRevision = GeometryRevision;
    State.StaticMeshResourceBuilds = StaticMeshResourceBuilds;
    State.MaterialResourceBuilds = MaterialResourceBuilds;
    State.RayTracingGeometryBuilds = RayTracingGeometryBuilds;
    States.Add(SceneObject.SceneObjectId, MoveTemp(State));
    OutError.Reset();
    return true;
}

static bool ValidateSceneObjectHierarchy(
    const TMap<FString, FSh3dSceneObjectRuntimeState>& States,
    TMap<FString, FSh3dSceneObjectGroupDescriptor>& Groups,
    const TArray<FSh3dSceneObjectGroupDescriptor>& SceneObjectGroups,
    FString& OutError)
{
    TMap<FString, FSh3dSceneObjectGroupDescriptor> Staged;
    for (const FSh3dSceneObjectGroupDescriptor& Group : SceneObjectGroups)
    {
        if (Group.SceneObjectId.IsEmpty() || States.Contains(Group.SceneObjectId)
            || Staged.Contains(Group.SceneObjectId))
        {
            OutError = TEXT("Scene Object group identity was empty, duplicated, or used by a renderable leaf");
            return false;
        }
        Staged.Add(Group.SceneObjectId, Group);
    }
    TMap<FString, FString> Parents;
    for (const TPair<FString, FSh3dSceneObjectGroupDescriptor>& Entry : Staged)
    {
        TSet<FString> Children;
        for (const FString& Child : Entry.Value.ChildSceneObjectIds)
        {
            if (Child.IsEmpty() || Child == Entry.Key || Children.Contains(Child)
                || (!States.Contains(Child) && !Staged.Contains(Child))
                || Parents.Contains(Child))
            {
                OutError = TEXT("Scene Object group had an invalid, duplicate, or multiply-owned child");
                return false;
            }
            Children.Add(Child);
            Parents.Add(Child, Entry.Key);
        }
    }
    for (const TPair<FString, FSh3dSceneObjectGroupDescriptor>& Entry : Staged)
    {
        const FString* ActualParent = Parents.Find(Entry.Key);
        if ((!Entry.Value.ParentSceneObjectId.IsEmpty()
                && (!ActualParent || *ActualParent != Entry.Value.ParentSceneObjectId))
            || (Entry.Value.ParentSceneObjectId.IsEmpty() && ActualParent))
        {
            OutError = TEXT("Scene Object group parent and child tables disagreed");
            return false;
        }
    }
    TSet<FString> Visited;
    TSet<FString> Visiting;
    TFunction<bool(const FString&)> Visit = [&](const FString& Identity)
    {
        if (States.Contains(Identity) || Visited.Contains(Identity))
        {
            return true;
        }
        const FSh3dSceneObjectGroupDescriptor* Group = Staged.Find(Identity);
        if (!Group || Visiting.Contains(Identity))
        {
            return false;
        }
        Visiting.Add(Identity);
        for (const FString& Child : Group->ChildSceneObjectIds)
        {
            if (!Visit(Child))
            {
                return false;
            }
        }
        Visiting.Remove(Identity);
        Visited.Add(Identity);
        return true;
    };
    for (const TPair<FString, FSh3dSceneObjectGroupDescriptor>& Entry : Staged)
    {
        if (!Visit(Entry.Key))
        {
            OutError = TEXT("Scene Object group hierarchy contained a cycle");
            return false;
        }
    }
    Groups = MoveTemp(Staged);
    OutError.Reset();
    return true;
}

bool FSh3dSceneObjectStateStore::ConfigureHierarchy(
    const TArray<FSh3dSceneObjectGroupDescriptor>& SceneObjectGroups,
    FString& OutError)
{
    FScopeLock Lock(&Mutex);
    return ValidateSceneObjectHierarchy(States, Groups, SceneObjectGroups, OutError);
}

bool FSh3dSceneObjectStateStore::ApplyStateUpdate(
    uint64 StateSequence,
    const FSh3dSceneObjectDescriptor& SceneObject,
    FString& OutError)
{
    FScopeLock Lock(&Mutex);
    FSh3dSceneObjectRuntimeState* State = States.Find(SceneObject.SceneObjectId);
    if (!State)
    {
        OutError = TEXT("State Update referenced an unknown Scene Object");
        return false;
    }
    if (StateSequence == 0 || StateSequence < LastBatchSequence)
    {
        OutError = TEXT("Scene Object State Update was stale");
        return false;
    }
    if (StateSequence == LastBatchSequence)
    {
        if (SceneObject == State->SceneObject)
        {
            return true;
        }
        OutError = TEXT("Scene Object state changed within one sequence");
        return false;
    }
    if (SceneObject.VisualAssetId != State->SceneObject.VisualAssetId
        || !SceneObjectStateIsValid(SceneObject))
    {
        OutError = TEXT("State Update cannot replace a Scene Object Visual Asset");
        return false;
    }
    State->SceneObject = SceneObject;
    State->LastStateSequence = StateSequence;
    LastBatchSequence = StateSequence;
    OutError.Reset();
    return true;
}

bool FSh3dSceneObjectStateStore::ConfigureInteraction(
    const FSh3dSceneInteractionState& NewInteraction,
    FString& OutError)
{
    FScopeLock Lock(&Mutex);
    TMap<FString, FSh3dSceneObjectRuntimeState> Staged = States;
    if (!ApplyInteractionState(NewInteraction, Staged, Groups, OutError))
    {
        return false;
    }
    States = MoveTemp(Staged);
    Interaction = NewInteraction;
    OutError.Reset();
    return true;
}

bool FSh3dSceneObjectStateStore::ApplyStateBatch(
    uint64 StateSequence,
    const TArray<FSh3dSceneObjectDescriptor>& ChangedSceneObjects,
    const TArray<FSh3dSceneObjectGroupDescriptor>& ChangedSceneObjectGroups,
    const FSh3dSceneInteractionState& NewInteraction,
    FString& OutError,
    const TArray<FSh3dSceneObjectGroupDescriptor>* ReplacementGroups)
{
    FScopeLock Lock(&Mutex);
    if (StateSequence == 0 || StateSequence < LastBatchSequence)
    {
        OutError = TEXT("Scene Object State batch was stale");
        return false;
    }
    if (StateSequence == LastBatchSequence)
    {
        bool bIdentical = NewInteraction == Interaction;
        if (ReplacementGroups)
        {
            bIdentical &= ReplacementGroups->Num() == Groups.Num();
            for (const FSh3dSceneObjectGroupDescriptor& Group : *ReplacementGroups)
            {
                const FSh3dSceneObjectGroupDescriptor* Current = Groups.Find(Group.SceneObjectId);
                bIdentical &= Current && Current->ParentSceneObjectId == Group.ParentSceneObjectId
                    && Current->ChildSceneObjectIds == Group.ChildSceneObjectIds
                    && Current->bVisible == Group.bVisible;
            }
        }
        for (const FSh3dSceneObjectDescriptor& Changed : ChangedSceneObjects)
        {
            const FSh3dSceneObjectRuntimeState* Current = States.Find(Changed.SceneObjectId);
            bIdentical &= Current && Current->SceneObject == Changed;
        }
        for (const FSh3dSceneObjectGroupDescriptor& Changed : ChangedSceneObjectGroups)
        {
            const FSh3dSceneObjectGroupDescriptor* Current = Groups.Find(Changed.SceneObjectId);
            bIdentical &= Current
                && Current->ParentSceneObjectId == Changed.ParentSceneObjectId
                && Current->ChildSceneObjectIds == Changed.ChildSceneObjectIds
                && Current->bVisible == Changed.bVisible;
        }
        if (bIdentical)
        {
            OutError.Reset();
            return true;
        }
        OutError = TEXT("Scene Object state changed within one batch sequence");
        return false;
    }
    TMap<FString, FSh3dSceneObjectRuntimeState> Staged = States;
    TMap<FString, FSh3dSceneObjectGroupDescriptor> StagedGroups = Groups;
    if (ReplacementGroups && !ValidateSceneObjectHierarchy(States, StagedGroups, *ReplacementGroups, OutError))
    {
        return false;
    }
    TSet<FString> ChangedIds;
    for (const FSh3dSceneObjectDescriptor& Changed : ChangedSceneObjects)
    {
        FSh3dSceneObjectRuntimeState* Current = Staged.Find(Changed.SceneObjectId);
        if (!Current || ChangedIds.Contains(Changed.SceneObjectId)
            || Changed.VisualAssetId != Current->SceneObject.VisualAssetId
            || !SceneObjectStateIsValid(Changed))
        {
            OutError = TEXT("State batch contained an unknown, duplicate, invalid, or asset-replacing Scene Object");
            return false;
        }
        ChangedIds.Add(Changed.SceneObjectId);
        Current->SceneObject = Changed;
        Current->LastStateSequence = StateSequence;
    }
    TSet<FString> ChangedGroupIds;
    for (const FSh3dSceneObjectGroupDescriptor& Changed : ChangedSceneObjectGroups)
    {
        FSh3dSceneObjectGroupDescriptor* Current = StagedGroups.Find(Changed.SceneObjectId);
        if (!Current || ChangedGroupIds.Contains(Changed.SceneObjectId)
            || Current->ParentSceneObjectId != Changed.ParentSceneObjectId
            || Current->ChildSceneObjectIds != Changed.ChildSceneObjectIds)
        {
            OutError = TEXT("State batch contained an unknown, duplicate, or structurally changed Scene Object group");
            return false;
        }
        ChangedGroupIds.Add(Changed.SceneObjectId);
        Current->bVisible = Changed.bVisible;
    }
    if (!ApplyInteractionState(NewInteraction, Staged, StagedGroups, OutError))
    {
        return false;
    }
    States = MoveTemp(Staged);
    Groups = MoveTemp(StagedGroups);
    Interaction = NewInteraction;
    LastBatchSequence = StateSequence;
    OutError.Reset();
    return true;
}

bool FSh3dSceneObjectStateStore::Find(
    const FString& SceneObjectId,
    FSh3dSceneObjectRuntimeState& OutState) const
{
    FScopeLock Lock(&Mutex);
    if (const FSh3dSceneObjectRuntimeState* State = States.Find(SceneObjectId))
    {
        OutState = *State;
        return true;
    }
    return false;
}

bool FSh3dSceneObjectStateStore::FindGroup(
    const FString& SceneObjectId,
    FSh3dSceneObjectGroupDescriptor& OutGroup) const
{
    FScopeLock Lock(&Mutex);
    if (const FSh3dSceneObjectGroupDescriptor* Group = Groups.Find(SceneObjectId))
    {
        OutGroup = *Group;
        return true;
    }
    return false;
}

bool FSh3dSceneObjectStateStore::ApplyGeometryUpdate(
    uint64 GeometrySequence,
    const TArray<FSh3dSceneObjectGeometryReplacement>& Replacements,
    const TArray<FString>& DeletedSceneObjectIds,
    FString& OutError,
    const TArray<FSh3dSceneObjectGroupDescriptor>* ReplacementGroups,
    const FSh3dSceneInteractionState* NewInteraction)
{
    FScopeLock Lock(&Mutex);
    if (GeometrySequence == 0 || GeometrySequence < LastGeometrySequence)
    {
        OutError = TEXT("Geometry Update sequence was stale");
        return false;
    }
    if (GeometrySequence == LastGeometrySequence)
    {
        bool bIdentical = true;
        for (const FSh3dSceneObjectGeometryReplacement& Replacement : Replacements)
        {
            const FSh3dSceneObjectRuntimeState* Current = States.Find(
                Replacement.SceneObject.SceneObjectId);
            bIdentical &= Current
                && Current->SceneObject == Replacement.SceneObject
                && Current->GeometryRevision == Replacement.GeometryRevision
                && Current->StaticMeshResourceBuilds == Replacement.StaticMeshResourceBuilds
                && Current->MaterialResourceBuilds == Replacement.MaterialResourceBuilds
                && Current->RayTracingGeometryBuilds == Replacement.RayTracingGeometryBuilds;
        }
        for (const FString& Deleted : DeletedSceneObjectIds)
        {
            bIdentical &= !States.Contains(Deleted);
        }
        if (bIdentical)
        {
            OutError.Reset();
            return true;
        }
        OutError = TEXT("Geometry Update changed within one sequence");
        return false;
    }

    TSet<FString> DeletedIds;
    for (const FString& Deleted : DeletedSceneObjectIds)
    {
        if (Deleted.IsEmpty() || DeletedIds.Contains(Deleted) || !States.Contains(Deleted))
        {
            OutError = TEXT("Geometry Update deleted an unknown, empty, or duplicate Scene Object identity");
            return false;
        }
        for (const TPair<FString, FSh3dSceneObjectGroupDescriptor>& Entry : Groups)
        {
            if (!ReplacementGroups && Entry.Value.ChildSceneObjectIds.Contains(Deleted))
            {
                OutError = TEXT("Geometry Update cannot delete a Scene Object owned by an unchanged group");
                return false;
            }
        }
        DeletedIds.Add(Deleted);
    }

    TMap<FString, FSh3dSceneObjectRuntimeState> Staged = States;
    TSet<FString> ReplacementIds;
    for (const FSh3dSceneObjectGeometryReplacement& Replacement : Replacements)
    {
        const FString& Identity = Replacement.SceneObject.SceneObjectId;
        if (!SceneObjectStateIsValid(Replacement.SceneObject)
            || !Sh3dLiveBridgeProtocol::IsLowerHex(Replacement.GeometryRevision, 64)
            || ReplacementIds.Contains(Identity) || DeletedIds.Contains(Identity)
            || Groups.Contains(Identity))
        {
            OutError = TEXT("Geometry Update contained an invalid, duplicate, deleted, or group-owned replacement");
            return false;
        }
        ReplacementIds.Add(Identity);
        FSh3dSceneObjectRuntimeState State;
        if (const FSh3dSceneObjectRuntimeState* Previous = States.Find(Identity))
        {
            State.bHovered = Previous->bHovered;
            State.bSelected = Previous->bSelected;
            State.LastStateSequence = Previous->LastStateSequence;
        }
        State.SceneObject = Replacement.SceneObject;
        State.GeometryRevision = Replacement.GeometryRevision;
        State.StaticMeshResourceBuilds = Replacement.StaticMeshResourceBuilds;
        State.MaterialResourceBuilds = Replacement.MaterialResourceBuilds;
        State.RayTracingGeometryBuilds = Replacement.RayTracingGeometryBuilds;
        Staged.Add(Identity, MoveTemp(State));
    }
    for (const FString& Deleted : DeletedIds)
    {
        Staged.Remove(Deleted);
    }
    TMap<FString, FSh3dSceneObjectGroupDescriptor> StagedGroups = Groups;
    if (ReplacementGroups && !ValidateSceneObjectHierarchy(Staged, StagedGroups, *ReplacementGroups, OutError))
    {
        return false;
    }
    if (NewInteraction && !ApplyInteractionState(*NewInteraction, Staged, StagedGroups, OutError))
    {
        return false;
    }
    Groups = MoveTemp(StagedGroups);
    if (NewInteraction) { Interaction = *NewInteraction; }
    States = MoveTemp(Staged);
    LastGeometrySequence = GeometrySequence;
    OutError.Reset();
    return true;
}

void FSh3dSceneObjectStateStore::Reset()
{
    FScopeLock Lock(&Mutex);
    States.Reset();
    Groups.Reset();
    Interaction = FSh3dSceneInteractionState();
    LastBatchSequence = 0;
    LastGeometrySequence = 0;
}

FSh3dLiveBridge::FSh3dLiveBridge(
    FString InPipeName,
    FString InSessionId,
    FString InSessionDirectory)
    : PipeName(MoveTemp(InPipeName))
    , SessionId(MoveTemp(InSessionId))
    , SessionDirectory(MoveTemp(InSessionDirectory))
{
}

FSh3dLiveBridge::~FSh3dLiveBridge()
{
    Shutdown();
}

bool FSh3dLiveBridge::Start()
{
    if (Thread.IsValid() || !Sh3dLiveBridgeProtocol::IsLowerHex(SessionId, 32))
    {
        return false;
    }
    bStopping = false;
    Thread.Reset(FRunnableThread::Create(this, TEXT("Sh3dLiveBridge")));
    return Thread.IsValid();
}

void FSh3dLiveBridge::Shutdown()
{
    bStopping = true;
    Disconnect();
    if (Thread.IsValid())
    {
        Thread->WaitForCompletion();
        Thread.Reset();
    }
    ConnectionTelemetry.RecordStopped();
}

void FSh3dLiveBridge::Stop()
{
    bStopping = true;
    Disconnect();
}

uint32 FSh3dLiveBridge::Run()
{
    while (!bStopping)
    {
        if (!Connect() || !PumpConnection())
        {
            ConnectionTelemetry.RecordDisconnected(
#if PLATFORM_WINDOWS
                GetLastError()
#else
                0
#endif
            );
            Disconnect();
            bNegotiated = false;
            if (!bStopping)
            {
                FPlatformProcess::Sleep(0.1f);
            }
        }
    }
    Disconnect();
    return 0;
}

bool FSh3dLiveBridge::DequeueCompleteScene(FSh3dLiveSceneOffer& OutOffer)
{
    return CompleteScenes.Dequeue(OutOffer);
}

bool FSh3dLiveBridge::DequeueCameraState(FSh3dCameraStateUpdate& OutUpdate)
{
    return CameraInbox.ConsumeNewest(OutUpdate);
}

bool FSh3dLiveBridge::DequeueViewportState(FSh3dViewportStateUpdate& OutUpdate)
{
    return ViewportInbox.ConsumeNewest(OutUpdate);
}

bool FSh3dLiveBridge::DequeueSceneObjectState(FSh3dSceneObjectStateUpdate& OutUpdate)
{
    return SceneObjectStates.Dequeue(OutUpdate);
}

bool FSh3dLiveBridge::DequeueSceneObjectStateBatch(FSh3dSceneObjectStateBatch& OutBatch)
{
    return SceneObjectStateBatches.Dequeue(OutBatch);
}

bool FSh3dLiveBridge::DequeueGeometryUpdate(FSh3dGeometryUpdate& OutUpdate)
{
    return GeometryUpdates.Dequeue(OutUpdate);
}

bool FSh3dLiveBridge::DequeueMaterialStateUpdate(FSh3dMaterialStateUpdate& OutUpdate)
{
    return MaterialStateUpdates.Dequeue(OutUpdate);
}

bool FSh3dLiveBridge::DequeueLightStateUpdate(FSh3dLightStateUpdate& OutUpdate)
{
    return LightStateUpdates.Dequeue(OutUpdate);
}

bool FSh3dLiveBridge::DequeueEnvironmentStateUpdate(FSh3dEnvironmentStateUpdate& OutUpdate)
{
    return EnvironmentStateUpdates.Dequeue(OutUpdate);
}

ESh3dCameraFeedbackMode FSh3dLiveBridge::GetCameraFeedbackMode() const
{
    return static_cast<ESh3dCameraFeedbackMode>(CameraFeedbackMode.Load());
}

FSh3dLiveConnectionSnapshot FSh3dLiveBridge::GetConnectionSnapshot() const
{
    return ConnectionTelemetry.Snapshot();
}

bool FSh3dLiveBridge::DequeueDiagnostic(FString& OutMessage)
{
    return Diagnostics.Dequeue(OutMessage);
}

bool FSh3dLiveBridge::Connect()
{
#if PLATFORM_WINDOWS
    {
        FScopeLock Lock(&PipeHandleMutex);
        if (PipeHandle)
        {
            return true;
        }
    }
    ConnectionTelemetry.RecordConnecting();
    if (!WaitNamedPipeW(*PipeName, 100))
    {
        ConnectionTelemetry.RecordConnectFailure(GetLastError());
        return false;
    }
    HANDLE NewHandle = CreateFileW(
        *PipeName,
        GENERIC_READ | GENERIC_WRITE,
        0,
        nullptr,
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL,
        nullptr);
    if (NewHandle == INVALID_HANDLE_VALUE)
    {
        ConnectionTelemetry.RecordConnectFailure(GetLastError());
        return false;
    }
    FScopeLock Lock(&PipeHandleMutex);
    if (bStopping)
    {
        CloseHandle(NewHandle);
        return false;
    }
    PipeHandle = NewHandle;
    ConnectionTelemetry.RecordConnected();
    return true;
#else
    return false;
#endif
}

void FSh3dLiveBridge::Disconnect()
{
#if PLATFORM_WINDOWS
    FScopeLock Lock(&PipeHandleMutex);
    if (PipeHandle)
    {
        CloseHandle(static_cast<HANDLE>(PipeHandle));
        PipeHandle = nullptr;
    }
#endif
}

bool FSh3dLiveBridge::PumpConnection()
{
    while (!bStopping)
    {
        FString Outbound;
        while (OutboundJson.Dequeue(Outbound))
        {
            if (!WriteFrame(Outbound))
            {
                return false;
            }
        }

#if PLATFORM_WINDOWS
        DWORD Available = 0;
        HANDLE Handle = nullptr;
        {
            FScopeLock Lock(&PipeHandleMutex);
            Handle = static_cast<HANDLE>(PipeHandle);
        }
        if (!Handle || !PeekNamedPipe(Handle, nullptr, 0, nullptr, &Available, nullptr))
        {
            return false;
        }
        if (Available >= sizeof(uint32))
        {
            FString Json;
            if (!ReadFrame(Json) || !ProcessEnvelope(Json))
            {
                return false;
            }
        }
        else
        {
            FPlatformProcess::Sleep(0.005f);
        }
#else
        return false;
#endif
    }
    return true;
}

bool FSh3dLiveBridge::ReadFrame(FString& OutJson)
{
#if PLATFORM_WINDOWS
    HANDLE Handle = nullptr;
    {
        FScopeLock Lock(&PipeHandleMutex);
        Handle = static_cast<HANDLE>(PipeHandle);
    }
    if (!Handle)
    {
        return false;
    }
    uint8 Prefix[4] = {};
    DWORD Read = 0;
    if (!ReadFile(Handle, Prefix, sizeof(Prefix), &Read, nullptr) || Read != sizeof(Prefix))
    {
        return false;
    }
    const uint32 Length = ReadLe32(Prefix);
    if (Length == 0 || Length > Sh3dLiveBridgeProtocol::MaximumControlJsonBytes)
    {
        Diagnostics.Enqueue(TEXT("live control frame length was outside the allowed range"));
        return false;
    }
    TArray<uint8> Utf8;
    Utf8.SetNumUninitialized(Length + 1);
    uint32 Offset = 0;
    while (Offset < Length && !bStopping)
    {
        DWORD Chunk = 0;
        if (!ReadFile(Handle, Utf8.GetData() + Offset, Length - Offset, &Chunk, nullptr) || Chunk == 0)
        {
            return false;
        }
        Offset += Chunk;
    }
    if (Offset != Length)
    {
        return false;
    }
    Utf8[Length] = 0;
    FUTF8ToTCHAR Converted(reinterpret_cast<const ANSICHAR*>(Utf8.GetData()), Length);
    if (Converted.Length() <= 0)
    {
        return false;
    }
    OutJson = FString(Converted.Length(), Converted.Get());
    return true;
#else
    return false;
#endif
}

bool FSh3dLiveBridge::WriteFrame(const FString& Json)
{
#if PLATFORM_WINDOWS
    FTCHARToUTF8 Utf8(*Json);
    if (Utf8.Length() <= 0 || Utf8.Length() > static_cast<int32>(Sh3dLiveBridgeProtocol::MaximumControlJsonBytes))
    {
        return false;
    }
    TArray<uint8> Frame;
    Frame.SetNumUninitialized(4 + Utf8.Length());
    const uint32 Length = Utf8.Length();
    Frame[0] = Length & 0xff;
    Frame[1] = (Length >> 8) & 0xff;
    Frame[2] = (Length >> 16) & 0xff;
    Frame[3] = (Length >> 24) & 0xff;
    FMemory::Memcpy(Frame.GetData() + 4, Utf8.Get(), Utf8.Length());
    HANDLE Handle = nullptr;
    {
        FScopeLock Lock(&PipeHandleMutex);
        Handle = static_cast<HANDLE>(PipeHandle);
    }
    int32 Offset = 0;
    while (Offset < Frame.Num())
    {
        DWORD Written = 0;
        if (!WriteFile(Handle, Frame.GetData() + Offset, Frame.Num() - Offset, &Written, nullptr) || Written == 0)
        {
            return false;
        }
        Offset += Written;
    }
    return true;
#else
    return false;
#endif
}

bool FSh3dLiveBridge::ProcessEnvelope(const FString& Json)
{
    ConnectionTelemetry.RecordEnvelope();
    TSharedPtr<FJsonObject> Envelope;
    const TSharedRef<TJsonReader<>> Reader = TJsonReaderFactory<>::Create(Json);
    if (!FJsonSerializer::Deserialize(Reader, Envelope) || !Envelope.IsValid())
    {
        Diagnostics.Enqueue(TEXT("host sent invalid control JSON"));
        return false;
    }
    uint16 EnvelopeVersion = 0;
    uint16 ProtocolVersion = 0;
    uint64 ModelGeneration = 0;
    uint64 MessageSequence = 0;
    FString EnvelopeSession;
    const TSharedPtr<FJsonObject> Message = ObjectField(Envelope, TEXT("message"));
    const TSharedPtr<FJsonObject> Payload = ObjectField(Message, TEXT("payload"));
    FString Kind;
    if (!JsonUInt16(Envelope, TEXT("envelope_version"), EnvelopeVersion)
        || EnvelopeVersion != Sh3dLiveBridgeProtocol::EnvelopeVersion
        || !JsonUInt16(Envelope, TEXT("protocol_version"), ProtocolVersion)
        || !Envelope->TryGetStringField(TEXT("session_id"), EnvelopeSession)
        || EnvelopeSession != SessionId
        || !JsonUInt64Exact(Envelope, TEXT("model_generation"), ModelGeneration)
        || !JsonUInt64Exact(Envelope, TEXT("message_sequence"), MessageSequence)
        || !Message.IsValid() || !Payload.IsValid()
        || !Message->TryGetStringField(TEXT("kind"), Kind))
    {
        Diagnostics.Enqueue(TEXT("host sent an invalid live envelope"));
        return false;
    }
    if (Kind == TEXT("hello"))
    {
        if (ProtocolVersion != 0 || ModelGeneration != 0)
        {
            return false;
        }
        return ProcessHostHello(Envelope, Payload, MessageSequence);
    }
    if (Kind == TEXT("incompatible"))
    {
        Diagnostics.Enqueue(TEXT("host and viewer have no compatible live protocol"));
        return false;
    }
    if (!bNegotiated || ProtocolVersion != Sh3dLiveBridgeProtocol::LiveProtocolVersion)
    {
        QueueProtocolError(TEXT("protocol_not_selected"), TEXT("message arrived before protocol selection"), ModelGeneration, MessageSequence);
        return false;
    }
    if (Kind == TEXT("protocol_selected"))
    {
        uint16 Selected = 0;
        return JsonUInt16(Payload, TEXT("selected_version"), Selected)
            && Selected == Sh3dLiveBridgeProtocol::LiveProtocolVersion;
    }
    if (Kind == TEXT("camera_feedback_mode"))
    {
        FString Mode;
        if (ModelGeneration != 0 || !Payload->TryGetStringField(TEXT("mode"), Mode))
        {
            QueueProtocolError(TEXT("invalid_payload"), TEXT("camera feedback mode was invalid"), ModelGeneration, MessageSequence);
            return true;
        }
        if (Mode == TEXT("embedded_host_authoritative"))
        {
            CameraFeedbackMode = static_cast<uint8>(ESh3dCameraFeedbackMode::EmbeddedHostAuthoritative);
        }
        else if (Mode == TEXT("standalone_diagnostic"))
        {
            CameraFeedbackMode = static_cast<uint8>(ESh3dCameraFeedbackMode::StandaloneDiagnostic);
        }
        else
        {
            QueueProtocolError(TEXT("invalid_payload"), TEXT("camera feedback mode was unsupported"), 0, MessageSequence);
        }
        return true;
    }
    if (Kind == TEXT("camera_state_update"))
    {
        FSh3dCameraStateUpdate Update;
        Update.ModelGeneration = ModelGeneration;
        Update.MessageSequence = MessageSequence;
        FString CameraSequence;
        double Fov = 0.0;
        if (ModelGeneration == 0
            || !Payload->TryGetStringField(TEXT("camera_sequence"), CameraSequence)
            || !Sh3dLiveBridgeProtocol::ParseFixedHex64(CameraSequence, Update.CameraSequence)
            || Update.CameraSequence == 0
            || !Payload->TryGetStringField(TEXT("camera_kind"), Update.CameraKind)
            || (Update.CameraKind != TEXT("top") && Update.CameraKind != TEXT("observer"))
            || !JsonVector3(Payload, TEXT("position_cm"), Update.PositionCm)
            || !JsonVector3(Payload, TEXT("forward"), Update.Forward)
            || !JsonVector3(Payload, TEXT("up"), Update.Up)
            || Update.Forward.IsNearlyZero() || Update.Up.IsNearlyZero()
            || !Payload->TryGetNumberField(TEXT("horizontal_field_of_view_degrees"), Fov)
            || !FMath::IsFinite(Fov) || Fov <= 1.0 || Fov >= 179.0
            || !JsonCameraProjectionOffset(Payload, Update.ProjectionOffset)
            || !JsonInt64Exact(Payload, TEXT("time_epoch_millis"), Update.TimeEpochMillis))
        {
            QueueProtocolError(TEXT("invalid_payload"), TEXT("camera State Update pose, lens, projection, time, or identity was invalid"), ModelGeneration, MessageSequence);
            return true;
        }
        Update.HorizontalFieldOfViewDegrees = static_cast<float>(Fov);
        const TSharedPtr<FJsonValue>* SunValue = Payload->Values.Find(TEXT("sun"));
        if (!SunValue || !SunValue->IsValid())
        {
            QueueProtocolError(TEXT("invalid_payload"), TEXT("camera State Update omitted sun state"), ModelGeneration, MessageSequence);
            return true;
        }
        if ((*SunValue)->Type != EJson::Null)
        {
            const TSharedPtr<FJsonObject> SunObject = (*SunValue)->AsObject();
            FSh3dCameraSunState Sun;
            FVector Color;
            if (!SunObject.IsValid()
                || !JsonVector3(SunObject, TEXT("direction"), Sun.Direction)
                || Sun.Direction.IsNearlyZero()
                || !JsonVector3(SunObject, TEXT("color_linear"), Color)
                || !SunObject->TryGetBoolField(TEXT("daylight"), Sun.bDaylight))
            {
                QueueProtocolError(TEXT("invalid_payload"), TEXT("camera State Update sun was invalid"), ModelGeneration, MessageSequence);
                return true;
            }
            Sun.ColorLinear = FLinearColor(Color.X, Color.Y, Color.Z);
            Update.Sun = Sun;
        }
        FString Error;
        if (!CameraInbox.Submit(Update, Error))
        {
            if (Error.Contains(TEXT("stale"), ESearchCase::IgnoreCase))
            {
                Diagnostics.Enqueue(Error);
            }
            else
            {
                QueueProtocolError(TEXT("stale_message"), Error, ModelGeneration, MessageSequence);
            }
        }
        return true;
    }
    if (Kind == TEXT("viewport_state_update"))
    {
        FSh3dViewportStateUpdate Update;
        Update.ModelGeneration = ModelGeneration;
        Update.MessageSequence = MessageSequence;
        FString ViewportSequence;
        FString ConvergenceGate;
        FString Quality;
        const TArray<TSharedPtr<FJsonValue>>* PhysicalSize = nullptr;
        const TArray<TSharedPtr<FJsonValue>>* InternalSize = nullptr;
        double PhysicalWidth = 0.0;
        double PhysicalHeight = 0.0;
        double InternalWidth = 0.0;
        double InternalHeight = 0.0;
        if (!Payload->TryGetStringField(TEXT("viewport_sequence"), ViewportSequence)
            || !Sh3dLiveBridgeProtocol::ParseFixedHex64(ViewportSequence, Update.ViewportSequence)
            || !Payload->TryGetStringField(TEXT("convergence_gate"), ConvergenceGate)
            || !Sh3dLiveBridgeProtocol::ParseFixedHex64(ConvergenceGate, Update.ConvergenceGate)
            || !Payload->TryGetStringField(TEXT("quality"), Quality)
            || !Payload->TryGetBoolField(TEXT("visible"), Update.bVisible)
            || !Payload->TryGetBoolField(TEXT("render_suspended"), Update.bRenderSuspended)
            || !Payload->TryGetArrayField(TEXT("physical_size"), PhysicalSize) || !PhysicalSize
            || PhysicalSize->Num() != 2
            || !(*PhysicalSize)[0]->TryGetNumber(PhysicalWidth)
            || !(*PhysicalSize)[1]->TryGetNumber(PhysicalHeight)
            || !Payload->TryGetArrayField(TEXT("internal_size"), InternalSize) || !InternalSize
            || InternalSize->Num() != 2
            || !(*InternalSize)[0]->TryGetNumber(InternalWidth)
            || !(*InternalSize)[1]->TryGetNumber(InternalHeight)
            || !FMath::IsNearlyEqual(PhysicalWidth, FMath::RoundToDouble(PhysicalWidth))
            || !FMath::IsNearlyEqual(PhysicalHeight, FMath::RoundToDouble(PhysicalHeight))
            || !FMath::IsNearlyEqual(InternalWidth, FMath::RoundToDouble(InternalWidth))
            || !FMath::IsNearlyEqual(InternalHeight, FMath::RoundToDouble(InternalHeight))
            || PhysicalWidth <= 0.0 || PhysicalWidth > MAX_int32
            || PhysicalHeight <= 0.0 || PhysicalHeight > MAX_int32
            || InternalWidth <= 0.0 || InternalWidth > MAX_int32
            || InternalHeight <= 0.0 || InternalHeight > MAX_int32
            || (Quality != TEXT("interactive") && Quality != TEXT("settled")))
        {
            QueueProtocolError(TEXT("invalid_payload"), TEXT("viewport State Update was invalid"), ModelGeneration, MessageSequence);
            return true;
        }
        Update.Quality = Quality == TEXT("settled")
            ? ESh3dViewportQuality::Settled
            : ESh3dViewportQuality::Interactive;
        Update.PhysicalSize = FIntPoint(
            static_cast<int32>(PhysicalWidth),
            static_cast<int32>(PhysicalHeight));
        Update.InternalSize = FIntPoint(
            static_cast<int32>(InternalWidth),
            static_cast<int32>(InternalHeight));
        const auto ReadIds = [&Payload](const TCHAR* Key, TArray<FString>& Ids) -> bool
        {
            if (!Payload->HasField(Key)) { return true; }
            const TArray<TSharedPtr<FJsonValue>>* Values = nullptr;
            if (!Payload->TryGetArrayField(Key, Values) || !Values) { return false; }
            for (const auto& Value : *Values)
            {
                FString Id;
                if (!Value->TryGetString(Id) || Id.IsEmpty()) { return false; }
                Ids.Add(MoveTemp(Id));
            }
            return true;
        };
        if (!ReadIds(TEXT("cut_walls"), Update.CutWalls) || !ReadIds(TEXT("hidden_objects"), Update.HiddenObjects))
        {
            QueueProtocolError(TEXT("invalid_payload"), TEXT("wall view identities were invalid"), ModelGeneration, MessageSequence);
            return true;
        }
        FString Error;
        if (!ViewportInbox.Submit(Update, Error))
        {
            if (Error.Contains(TEXT("stale"), ESearchCase::IgnoreCase))
            {
                Diagnostics.Enqueue(Error);
            }
            else
            {
                QueueProtocolError(TEXT("stale_message"), Error, ModelGeneration, MessageSequence);
            }
        }
        return true;
    }
    if (Kind == TEXT("scene_object_state_update"))
    {
        FSh3dSceneObjectStateUpdate Update;
        Update.MessageSequence = MessageSequence;
        FString StateSequence;
        if (!Payload->TryGetStringField(TEXT("state_sequence"), StateSequence)
            || !Sh3dLiveBridgeProtocol::ParseFixedHex64(StateSequence, Update.StateSequence)
            || Update.StateSequence == 0
            || !ParsePublication(ObjectField(Payload, TEXT("publication")), Update.Publication)
            || Update.Publication.ModelGeneration != ModelGeneration
            || !ParsePublication(ObjectField(Payload, TEXT("base_publication")), Update.BasePublication)
            || !ParseSceneObject(ObjectField(Payload, TEXT("scene_object")), Update.SceneObject))
        {
            QueueProtocolError(TEXT("invalid_payload"), TEXT("Scene Object State Update was invalid"), ModelGeneration, MessageSequence);
            return true;
        }
        SceneObjectStates.Enqueue(MoveTemp(Update));
        return true;
    }
    if (Kind == TEXT("scene_object_state_batch"))
    {
        FSh3dSceneObjectStateBatch Batch;
        Batch.MessageSequence = MessageSequence;
        FString StateSequence;
        const TArray<TSharedPtr<FJsonValue>>* ChangedValues = nullptr;
        const TArray<TSharedPtr<FJsonValue>>* ChangedGroupValues = nullptr;
        if (!Payload->TryGetStringField(TEXT("state_sequence"), StateSequence)
            || !Sh3dLiveBridgeProtocol::ParseFixedHex64(StateSequence, Batch.StateSequence)
            || Batch.StateSequence == 0
            || !ParsePublication(ObjectField(Payload, TEXT("publication")), Batch.Publication)
            || Batch.Publication.ModelGeneration != ModelGeneration
            || !ParsePublication(ObjectField(Payload, TEXT("base_publication")), Batch.BasePublication)
            || !Payload->TryGetArrayField(TEXT("changed_scene_objects"), ChangedValues) || !ChangedValues
            || !Payload->TryGetArrayField(TEXT("changed_scene_object_groups"), ChangedGroupValues) || !ChangedGroupValues
            || !ParseInteraction(ObjectField(Payload, TEXT("interaction")), Batch.Interaction))
        {
            QueueProtocolError(TEXT("invalid_payload"), TEXT("Scene Object State batch was invalid"), ModelGeneration, MessageSequence);
            return true;
        }
        for (const TSharedPtr<FJsonValue>& Value : *ChangedValues)
        {
            FSh3dSceneObjectDescriptor Changed;
            if (!ParseSceneObject(Value.IsValid() ? Value->AsObject() : nullptr, Changed))
            {
                QueueProtocolError(TEXT("invalid_payload"), TEXT("Scene Object State batch contained an invalid object"), ModelGeneration, MessageSequence);
                return true;
            }
            Batch.ChangedSceneObjects.Add(MoveTemp(Changed));
        }
        for (const TSharedPtr<FJsonValue>& Value : *ChangedGroupValues)
        {
            FSh3dSceneObjectGroupDescriptor Changed;
            if (!ParseSceneObjectGroup(Value.IsValid() ? Value->AsObject() : nullptr, Changed))
            {
                QueueProtocolError(TEXT("invalid_payload"), TEXT("Scene Object State batch contained an invalid group"), ModelGeneration, MessageSequence);
                return true;
            }
            Batch.ChangedSceneObjectGroups.Add(MoveTemp(Changed));
        }
        if (Payload->HasField(TEXT("replacement_scene_object_groups")))
        {
            const TArray<TSharedPtr<FJsonValue>>* Values = nullptr;
            if (!Payload->TryGetArrayField(TEXT("replacement_scene_object_groups"), Values) || !Values)
            {
                QueueProtocolError(TEXT("invalid_payload"), TEXT("Hierarchy replacement was invalid"), ModelGeneration, MessageSequence);
                return true;
            }
            TArray<FSh3dSceneObjectGroupDescriptor> Groups;
            for (const TSharedPtr<FJsonValue>& Value : *Values)
            {
                FSh3dSceneObjectGroupDescriptor Group;
                if (!ParseSceneObjectGroup(Value.IsValid() ? Value->AsObject() : nullptr, Group))
                {
                    QueueProtocolError(TEXT("invalid_payload"), TEXT("Hierarchy replacement contained an invalid group"), ModelGeneration, MessageSequence);
                    return true;
                }
                Groups.Add(MoveTemp(Group));
            }
            Batch.ReplacementSceneObjectGroups = MoveTemp(Groups);
        }
        SceneObjectStateBatches.Enqueue(MoveTemp(Batch));
        return true;
    }
    if (Kind == TEXT("geometry_update"))
    {
        FSh3dGeometryUpdate Update;
        Update.MessageSequence = MessageSequence;
        FString GeometrySequence;
        const TArray<TSharedPtr<FJsonValue>>* VisualAssetValues = nullptr;
        const TArray<TSharedPtr<FJsonValue>>* TextureAssetValues = nullptr;
        const TArray<TSharedPtr<FJsonValue>>* UpsertValues = nullptr;
        const TArray<TSharedPtr<FJsonValue>>* DeletedValues = nullptr;
        const TArray<TSharedPtr<FJsonValue>>* ChangedMaterialValues = nullptr;
        const TArray<TSharedPtr<FJsonValue>>* PayloadValues = nullptr;
        if (!ParseOptionalSceneFormat(Payload, Update.SceneFormatVersion)
            || !Payload->TryGetStringField(TEXT("geometry_sequence"), GeometrySequence)
            || !Sh3dLiveBridgeProtocol::ParseFixedHex64(GeometrySequence, Update.GeometrySequence)
            || Update.GeometrySequence == 0
            || !ParsePublication(ObjectField(Payload, TEXT("publication")), Update.Publication)
            || Update.Publication.ModelGeneration != ModelGeneration
            || !ParsePublication(ObjectField(Payload, TEXT("base_publication")), Update.BasePublication)
            || !Payload->TryGetArrayField(TEXT("visual_assets"), VisualAssetValues) || !VisualAssetValues
            || !Payload->TryGetArrayField(TEXT("texture_assets"), TextureAssetValues) || !TextureAssetValues
            || !Payload->TryGetArrayField(TEXT("upserted_scene_objects"), UpsertValues) || !UpsertValues
            || !Payload->TryGetArrayField(TEXT("deleted_scene_object_ids"), DeletedValues) || !DeletedValues
            || !Payload->TryGetArrayField(TEXT("changed_material_bindings"), ChangedMaterialValues) || !ChangedMaterialValues
            || !Payload->TryGetArrayField(TEXT("payloads"), PayloadValues) || !PayloadValues)
        {
            RequestRecovery(TEXT("Geometry Update identity or fields were invalid"), ModelGeneration, MessageSequence);
            return true;
        }

        FString Error;
        if (!ValidateFileSnapshotReference(
                ObjectField(Payload, TEXT("recovery")),
                ModelGeneration,
                Update.Publication.PublicationSha256,
                Error))
        {
            RequestRecovery(Error.IsEmpty() ? TEXT("Geometry Update recovery reference was invalid") : Error,
                ModelGeneration,
                MessageSequence);
            return true;
        }

        TSet<FString> VisualAssetIds;
        for (const TSharedPtr<FJsonValue>& Value : *VisualAssetValues)
        {
            FSh3dVisualAssetDescriptor Asset;
            if (!ParseVisualAsset(Value.IsValid() ? Value->AsObject() : nullptr, Asset, Update.SceneFormatVersion)
                || VisualAssetIds.Contains(Asset.VisualAssetId))
            {
                RequestRecovery(TEXT("Geometry Update contained an invalid or duplicate Visual Asset"), ModelGeneration, MessageSequence);
                return true;
            }
            VisualAssetIds.Add(Asset.VisualAssetId);
            Update.VisualAssets.Add(MoveTemp(Asset));
        }

        TSet<FString> TextureAssetIds;
        for (const TSharedPtr<FJsonValue>& Value : *TextureAssetValues)
        {
            FSh3dTextureVisualAssetDescriptor Asset;
            if (!ParseTextureVisualAsset(Value.IsValid() ? Value->AsObject() : nullptr, Asset)
                || TextureAssetIds.Contains(Asset.TextureAssetId))
            {
                RequestRecovery(TEXT("Geometry Update contained an invalid or duplicate Texture Visual Asset"), ModelGeneration, MessageSequence);
                return true;
            }
            TextureAssetIds.Add(Asset.TextureAssetId);
            Update.TextureAssets.Add(MoveTemp(Asset));
        }

        TSet<FString> UpsertIds;
        for (const TSharedPtr<FJsonValue>& Value : *UpsertValues)
        {
            FSh3dSceneObjectDescriptor Object;
            if (!ParseSceneObject(Value.IsValid() ? Value->AsObject() : nullptr, Object)
                || UpsertIds.Contains(Object.SceneObjectId)
                || !VisualAssetIds.Contains(Object.VisualAssetId))
            {
                RequestRecovery(TEXT("Geometry Update contained an invalid, duplicate, or unresolved Scene Object"), ModelGeneration, MessageSequence);
                return true;
            }
            UpsertIds.Add(Object.SceneObjectId);
            Update.UpsertedSceneObjects.Add(MoveTemp(Object));
        }

        TSet<FString> DeletedIds;
        for (const TSharedPtr<FJsonValue>& Value : *DeletedValues)
        {
            FString SceneObjectId;
            if (!Value.IsValid() || !Value->TryGetString(SceneObjectId) || SceneObjectId.IsEmpty()
                || DeletedIds.Contains(SceneObjectId) || UpsertIds.Contains(SceneObjectId))
            {
                RequestRecovery(TEXT("Geometry Update contained an invalid, duplicate, or conflicting deletion"), ModelGeneration, MessageSequence);
                return true;
            }
            DeletedIds.Add(SceneObjectId);
            Update.DeletedSceneObjectIds.Add(MoveTemp(SceneObjectId));
        }


        TSet<FString> ChangedMaterialIds;
        for (const TSharedPtr<FJsonValue>& Value : *ChangedMaterialValues)
        {
            FSh3dMaterialBindingDescriptor Binding;
            if (!ParseMaterialBinding(Value.IsValid() ? Value->AsObject() : nullptr, Binding, Update.SceneFormatVersion)
                || ChangedMaterialIds.Contains(Binding.MaterialBindingId)
                || !UpsertIds.Contains(Binding.SceneObjectId))
            {
                RequestRecovery(TEXT("Geometry Update contained an invalid, duplicate, or non-upserted Material Binding"), ModelGeneration, MessageSequence);
                return true;
            }
            ChangedMaterialIds.Add(Binding.MaterialBindingId);
            Update.ChangedMaterialBindings.Add(MoveTemp(Binding));
        }

        for (const TSharedPtr<FJsonValue>& Value : *PayloadValues)
        {
            FSh3dLivePayload Mapped;
            if (!ValidateAndCopyPayload(
                    Value.IsValid() ? Value->AsObject() : nullptr,
                    ModelGeneration,
                    Update.Publication.PublicationSha256,
                    Mapped,
                    Error)
                || Update.Payloads.Contains(Mapped.LogicalName))
            {
                RequestRecovery(Error.IsEmpty() ? TEXT("Geometry Update contained a duplicate mapped payload") : Error,
                    ModelGeneration,
                    MessageSequence);
                return true;
            }
            Update.Payloads.Add(Mapped.LogicalName, MoveTemp(Mapped));
        }

        TSet<FString> ReferencedPayloads;
        for (const FSh3dVisualAssetDescriptor& Asset : Update.VisualAssets)
        {
            if (const FSh3dLivePayload* Geometry = Update.Payloads.Find(Asset.GeometryFile))
            {
                if (Geometry->Kind != ESh3dMappedPayloadKind::GeometryBin
                    || Geometry->PayloadSha256 != Asset.GeometryRevision)
                {
                    RequestRecovery(TEXT("Geometry Update Visual Asset resolved to a non-geometry mapping"), ModelGeneration, MessageSequence);
                    return true;
                }
                ReferencedPayloads.Add(Asset.GeometryFile);
            }
        }
        for (const FSh3dTextureVisualAssetDescriptor& Asset : Update.TextureAssets)
        {
            const FSh3dLivePayload* Texture = Update.Payloads.Find(Asset.TextureFile);
            if (!Texture || Texture->Kind != ESh3dMappedPayloadKind::TexturePng
                || Texture->PayloadSha256 != Asset.TextureRevision)
            {
                RequestRecovery(TEXT("Geometry Update Texture Visual Asset did not resolve to its PNG mapping"), ModelGeneration, MessageSequence);
                return true;
            }
            ReferencedPayloads.Add(Asset.TextureFile);
        }
        if (ReferencedPayloads.Num() != Update.Payloads.Num())
        {
            RequestRecovery(TEXT("Geometry Update contained an unreferenced mapped payload"), ModelGeneration, MessageSequence);
            return true;
        }
        if (Payload->HasField(TEXT("replacement_scene_object_groups")))
        {
            const TArray<TSharedPtr<FJsonValue>>* Values = nullptr;
            if (!Payload->TryGetArrayField(TEXT("replacement_scene_object_groups"), Values) || !Values)
            {
                QueueProtocolError(TEXT("invalid_payload"), TEXT("Hierarchy replacement was invalid"), ModelGeneration, MessageSequence);
                return true;
            }
            TArray<FSh3dSceneObjectGroupDescriptor> Groups;
            for (const TSharedPtr<FJsonValue>& Value : *Values)
            {
                FSh3dSceneObjectGroupDescriptor Group;
                if (!ParseSceneObjectGroup(Value.IsValid() ? Value->AsObject() : nullptr, Group))
                {
                    QueueProtocolError(TEXT("invalid_payload"), TEXT("Hierarchy replacement contained an invalid group"), ModelGeneration, MessageSequence);
                    return true;
                }
                Groups.Add(MoveTemp(Group));
            }
            Update.ReplacementSceneObjectGroups = MoveTemp(Groups);
        }
        if (Payload->HasField(TEXT("interaction")))
        {
            FSh3dSceneInteractionState Interaction;
            if (!ParseInteraction(ObjectField(Payload, TEXT("interaction")), Interaction))
            {
                QueueProtocolError(TEXT("invalid_payload"), TEXT("Geometry interaction was invalid"), ModelGeneration, MessageSequence);
                return true;
            }
            Update.Interaction = MoveTemp(Interaction);
        }
        GeometryUpdates.Enqueue(MoveTemp(Update));
        return true;
    }
    if (Kind == TEXT("material_state_update"))
    {
        FSh3dMaterialStateUpdate Update;
        Update.MessageSequence = MessageSequence;
        FString MaterialSequence;
        const TArray<TSharedPtr<FJsonValue>>* ChangedValues = nullptr;
        if (!ParseOptionalSceneFormat(Payload, Update.SceneFormatVersion)
            || !Payload->TryGetStringField(TEXT("material_sequence"), MaterialSequence)
            || !Sh3dLiveBridgeProtocol::ParseFixedHex64(MaterialSequence, Update.MaterialSequence)
            || Update.MaterialSequence == 0
            || !ParsePublication(ObjectField(Payload, TEXT("publication")), Update.Publication)
            || Update.Publication.ModelGeneration != ModelGeneration
            || !ParsePublication(ObjectField(Payload, TEXT("base_publication")), Update.BasePublication)
            || !Payload->TryGetArrayField(TEXT("changed_material_bindings"), ChangedValues)
            || !ChangedValues)
        {
            RequestRecovery(TEXT("Material State Update identity or fields were invalid"), ModelGeneration, MessageSequence);
            return true;
        }
        TSet<FString> BindingIds;
        for (const TSharedPtr<FJsonValue>& Value : *ChangedValues)
        {
            FSh3dMaterialBindingDescriptor Binding;
            if (!ParseMaterialBinding(Value.IsValid() ? Value->AsObject() : nullptr, Binding, Update.SceneFormatVersion)
                || BindingIds.Contains(Binding.MaterialBindingId))
            {
                RequestRecovery(TEXT("Material State Update contained an invalid or duplicate binding"), ModelGeneration, MessageSequence);
                return true;
            }
            BindingIds.Add(Binding.MaterialBindingId);
            Update.ChangedMaterialBindings.Add(MoveTemp(Binding));
        }
        MaterialStateUpdates.Enqueue(MoveTemp(Update));
        return true;
    }
    if (Kind == TEXT("light_state_update"))
    {
        FSh3dLightStateUpdate Update;
        Update.MessageSequence = MessageSequence;
        FString LightSequence;
        const TArray<TSharedPtr<FJsonValue>>* UpsertedValues = nullptr;
        if (!Payload->TryGetStringField(TEXT("light_sequence"), LightSequence)
            || !Sh3dLiveBridgeProtocol::ParseFixedHex64(LightSequence, Update.LightSequence)
            || Update.LightSequence == 0
            || !ParsePublication(ObjectField(Payload, TEXT("publication")), Update.Publication)
            || Update.Publication.ModelGeneration != ModelGeneration
            || !ParsePublication(ObjectField(Payload, TEXT("base_publication")), Update.BasePublication)
            || !Payload->TryGetArrayField(TEXT("upserted_lights"), UpsertedValues)
            || !UpsertedValues
            || !ParseStringArray(Payload, TEXT("deleted_light_ids"), Update.DeletedLightIds)
            || !ParseStringArray(Payload, TEXT("retained_light_ids"), Update.RetainedLightIds))
        {
            RequestRecovery(TEXT("Light State Update identity or fields were invalid"), ModelGeneration, MessageSequence);
            return true;
        }
        TSet<FString> ClassifiedIds;
        for (const TSharedPtr<FJsonValue>& Value : *UpsertedValues)
        {
            FSh3dLightDescriptor Light;
            if (!ParseLight(Value.IsValid() ? Value->AsObject() : nullptr, Light)
                || ClassifiedIds.Contains(Light.LightId))
            {
                RequestRecovery(TEXT("Light State Update contained an invalid or duplicate upsert"), ModelGeneration, MessageSequence);
                return true;
            }
            ClassifiedIds.Add(Light.LightId);
            Update.UpsertedLights.Add(MoveTemp(Light));
        }
        for (const FString& LightId : Update.DeletedLightIds)
        {
            if (ClassifiedIds.Contains(LightId))
            {
                RequestRecovery(TEXT("Light State Update deletion overlapped another classification"), ModelGeneration, MessageSequence);
                return true;
            }
            ClassifiedIds.Add(LightId);
        }
        for (const FString& LightId : Update.RetainedLightIds)
        {
            if (ClassifiedIds.Contains(LightId))
            {
                RequestRecovery(TEXT("Light State Update retained identity overlapped another classification"), ModelGeneration, MessageSequence);
                return true;
            }
            ClassifiedIds.Add(LightId);
        }
        LightStateUpdates.Enqueue(MoveTemp(Update));
        return true;
    }
    if (Kind == TEXT("environment_state_update"))
    {
        FSh3dEnvironmentStateUpdate Update;
        Update.MessageSequence = MessageSequence;
        FString EnvironmentSequence;
        const TArray<TSharedPtr<FJsonValue>>* ChangedValues = nullptr;
        const TArray<TSharedPtr<FJsonValue>>* RetainedValues = nullptr;
        if (!Payload->TryGetStringField(TEXT("environment_sequence"), EnvironmentSequence)
            || !Sh3dLiveBridgeProtocol::ParseFixedHex64(
                EnvironmentSequence,
                Update.EnvironmentSequence)
            || Update.EnvironmentSequence == 0
            || !ParsePublication(ObjectField(Payload, TEXT("publication")), Update.Publication)
            || Update.Publication.ModelGeneration != ModelGeneration
            || !ParsePublication(ObjectField(Payload, TEXT("base_publication")), Update.BasePublication)
            || !ParseEnvironment(ObjectField(Payload, TEXT("environment")), Update.Environment)
            || !Payload->TryGetArrayField(TEXT("changed_resources"), ChangedValues)
            || !ChangedValues
            || !Payload->TryGetArrayField(TEXT("retained_resources"), RetainedValues)
            || !RetainedValues)
        {
            RequestRecovery(TEXT("Environment State Update identity or fields were invalid"), ModelGeneration, MessageSequence);
            return true;
        }
        TSet<uint8> Resources;
        for (const TSharedPtr<FJsonValue>& Value : *ChangedValues)
        {
            ESh3dEnvironmentResource Resource;
            const uint8 ResourceValue = ParseEnvironmentResource(Value, Resource)
                ? static_cast<uint8>(Resource)
                : MAX_uint8;
            if (ResourceValue == MAX_uint8 || Resources.Contains(ResourceValue))
            {
                RequestRecovery(TEXT("Environment State Update contained an invalid changed resource"), ModelGeneration, MessageSequence);
                return true;
            }
            Resources.Add(ResourceValue);
            Update.ChangedResources.Add(Resource);
        }
        for (const TSharedPtr<FJsonValue>& Value : *RetainedValues)
        {
            ESh3dEnvironmentResource Resource;
            const uint8 ResourceValue = ParseEnvironmentResource(Value, Resource)
                ? static_cast<uint8>(Resource)
                : MAX_uint8;
            if (ResourceValue == MAX_uint8 || Resources.Contains(ResourceValue))
            {
                RequestRecovery(TEXT("Environment State Update contained an invalid retained resource"), ModelGeneration, MessageSequence);
                return true;
            }
            Resources.Add(ResourceValue);
            Update.RetainedResources.Add(Resource);
        }
        if (Resources.Num() != 5)
        {
            RequestRecovery(TEXT("Environment State Update did not classify every resource"), ModelGeneration, MessageSequence);
            return true;
        }
        EnvironmentStateUpdates.Enqueue(MoveTemp(Update));
        return true;
    }
    if (Kind == TEXT("complete_scene"))
    {
        return ProcessCompleteScene(Envelope, Payload, ModelGeneration, MessageSequence);
    }
    if (Kind == TEXT("snapshot_available"))
    {
        const TSharedPtr<FJsonObject> Publication = ObjectField(Payload, TEXT("publication"));
        uint64 PublicationGeneration = 0;
        FString PublicationSha;
        FString Error;
        if (!ParsePublication(Publication, PublicationGeneration, PublicationSha)
            || PublicationGeneration != ModelGeneration)
        {
            RequestRecovery(TEXT("invalid immutable snapshot identity"), ModelGeneration, MessageSequence);
            return true;
        }
        bool bReackCurrent = false;
        bool bDigestConflict = false;
        bool bAlreadyPending = false;
        {
            FScopeLock Lock(&AppliedMutex);
            bReackCurrent = (Applied.ModelGeneration == ModelGeneration
                    && Applied.PublicationSha256 == PublicationSha)
                || Applied.ModelGeneration > ModelGeneration;
            bDigestConflict = (Applied.ModelGeneration == ModelGeneration && Applied.ModelGeneration != 0
                    && Applied.PublicationSha256 != PublicationSha)
                || (PendingPublication.IsSet() && PendingPublication->Key == ModelGeneration
                    && PendingPublication->Value != PublicationSha);
            bAlreadyPending = PendingPublication.IsSet()
                && PendingPublication->Key == ModelGeneration
                && PendingPublication->Value == PublicationSha;
        }
        if (bReackCurrent)
        {
            QueueCurrentSceneUsable(MessageSequence);
            return true;
        }
        if (bDigestConflict)
        {
            RequestRecovery(TEXT("immutable snapshot digest conflicted with its generation"), ModelGeneration, MessageSequence);
            return true;
        }
        if (bAlreadyPending)
        {
            return true;
        }
        FSh3dLiveSceneOffer Recovered;
        if (!ValidateFileSnapshotReference(
                Payload,
                ModelGeneration,
                PublicationSha,
                Error,
                &Recovered))
        {
            RequestRecovery(Error.IsEmpty() ? TEXT("invalid immutable snapshot reference") : Error, ModelGeneration, MessageSequence);
        }
        else
        {
            Recovered.MessageSequence = MessageSequence;
            {
                FScopeLock Lock(&AppliedMutex);
                PendingPublication = TPair<uint64, FString>(ModelGeneration, PublicationSha);
            }
            CompleteScenes.Enqueue(MoveTemp(Recovered));
            Diagnostics.Enqueue(TEXT("validated immutable recovery snapshot and queued its detached scene"));
        }
        return true;
    }
    if (Kind == TEXT("protocol_error"))
    {
        FString Detail;
        Payload->TryGetStringField(TEXT("detail"), Detail);
        Diagnostics.Enqueue(FString::Printf(TEXT("host protocol error: %s"), *Detail));
        return true;
    }
    QueueProtocolError(TEXT("unknown_message_kind"), Kind, ModelGeneration, MessageSequence);
    return true;
}

bool FSh3dLiveBridge::ProcessHostHello(
    const TSharedPtr<FJsonObject>& Envelope,
    const TSharedPtr<FJsonObject>& Payload,
    uint64 MessageSequence)
{
    const TArray<TSharedPtr<FJsonValue>>* Versions = nullptr;
    bool bCommon = false;
    if (Payload->TryGetArrayField(TEXT("supported_versions"), Versions) && Versions)
    {
        for (const TSharedPtr<FJsonValue>& Value : *Versions)
        {
            double Version = 0.0;
            if (Value.IsValid() && Value->TryGetNumber(Version)
                && Version == Sh3dLiveBridgeProtocol::LiveProtocolVersion)
            {
                bCommon = true;
            }
        }
    }
    TSharedRef<FJsonObject> Response = MakeShared<FJsonObject>();
    TArray<TSharedPtr<FJsonValue>> Supported;
    Supported.Add(MakeShared<FJsonValueNumber>(Sh3dLiveBridgeProtocol::LiveProtocolVersion));
    Response->SetArrayField(TEXT("supported_versions"), Supported);
    if (bCommon)
    {
        Response->SetNumberField(TEXT("selected_version"), Sh3dLiveBridgeProtocol::LiveProtocolVersion);
    }
    else
    {
        Response->SetField(TEXT("selected_version"), MakeShared<FJsonValueNull>());
    }
    {
        FScopeLock Lock(&AppliedMutex);
        if (Applied.ModelGeneration != 0)
        {
            TSharedRef<FJsonObject> AppliedObject = MakeShared<FJsonObject>();
            AppliedObject->SetStringField(TEXT("model_generation"), FixedHex64(Applied.ModelGeneration));
            AppliedObject->SetStringField(TEXT("publication_sha256"), Applied.PublicationSha256);
            Response->SetObjectField(TEXT("applied"), AppliedObject);
        }
        else
        {
            Response->SetField(TEXT("applied"), MakeShared<FJsonValueNull>());
        }
    }
    QueueViewerMessage(TEXT("hello"), Response, 0, 0, MessageSequence);
    bNegotiated = bCommon;
    if (bNegotiated)
    {
        ConnectionTelemetry.RecordNegotiated();
    }
    return true;
}

bool FSh3dLiveBridge::ProcessCompleteScene(
    const TSharedPtr<FJsonObject>& Envelope,
    const TSharedPtr<FJsonObject>& Payload,
    uint64 ModelGeneration,
    uint64 MessageSequence)
{
    const TSharedPtr<FJsonObject> Publication = ObjectField(Payload, TEXT("publication"));
    const TSharedPtr<FJsonObject> Scene = ObjectField(Payload, TEXT("scene"));
    const TSharedPtr<FJsonObject> Recovery = ObjectField(Payload, TEXT("recovery"));
    uint64 PublicationGeneration = 0;
    FString PublicationSha;
    uint32 SceneFormatVersion = 0;
    if (!ParsePublication(Publication, PublicationGeneration, PublicationSha)
        || PublicationGeneration != ModelGeneration
        || !JsonUInt32(Payload, TEXT("scene_format_version"), SceneFormatVersion)
        || !Sh3dLiveBridgeProtocol::IsSupportedSceneFormat(SceneFormatVersion)
        || !Scene.IsValid())
    {
        RequestRecovery(TEXT("complete scene identity or format was invalid"), ModelGeneration, MessageSequence);
        return true;
    }

    bool bReackCurrent = false;
    bool bDigestConflict = false;
    bool bAlreadyPending = false;
    {
        FScopeLock Lock(&AppliedMutex);
        bReackCurrent = (Applied.ModelGeneration == ModelGeneration
                && Applied.PublicationSha256 == PublicationSha)
            || Applied.ModelGeneration > ModelGeneration;
        bDigestConflict = (Applied.ModelGeneration == ModelGeneration && Applied.ModelGeneration != 0
                && Applied.PublicationSha256 != PublicationSha)
            || (PendingPublication.IsSet() && PendingPublication->Key == ModelGeneration
                && PendingPublication->Value != PublicationSha);
        bAlreadyPending = PendingPublication.IsSet()
            && PendingPublication->Key == ModelGeneration
            && PendingPublication->Value == PublicationSha;
    }
    if (bReackCurrent)
    {
        QueueCurrentSceneUsable(MessageSequence);
        return true;
    }
    if (bDigestConflict)
    {
        RequestRecovery(TEXT("publication digest changed within one model generation"), ModelGeneration, MessageSequence);
        return true;
    }
    if (bAlreadyPending)
    {
        return true;
    }

    double SceneProtocol = 0.0;
    double SceneSequence = 0.0;
    double BaseSequence = 0.0;
    const TArray<TSharedPtr<FJsonValue>>* Retained = nullptr;
    if (!Scene->TryGetNumberField(TEXT("protocol_version"), SceneProtocol) || SceneProtocol != SceneFormatVersion
        || !Scene->TryGetNumberField(TEXT("sequence"), SceneSequence)
        || !FMath::IsFinite(SceneSequence) || SceneSequence != static_cast<double>(ModelGeneration)
        || !Scene->TryGetNumberField(TEXT("base_sequence"), BaseSequence) || BaseSequence != 0.0
        || !Scene->TryGetArrayField(TEXT("retained_groups"), Retained) || !Retained || Retained->Num() != 0)
    {
        RequestRecovery(TEXT("complete scene format did not match its full snapshot"), ModelGeneration, MessageSequence);
        return true;
    }

    FString Error;
    if (!ValidateFileSnapshotReference(Recovery, ModelGeneration, PublicationSha, Error))
    {
        RequestRecovery(Error, ModelGeneration, MessageSequence);
        return true;
    }

    const TArray<TSharedPtr<FJsonValue>>* References = nullptr;
    if (!Payload->TryGetArrayField(TEXT("payloads"), References) || !References)
    {
        RequestRecovery(TEXT("complete scene omitted mapped payload references"), ModelGeneration, MessageSequence);
        return true;
    }
    FSh3dLiveSceneOffer Offer;
    Offer.SceneFormatVersion = SceneFormatVersion;
    Offer.ModelGeneration = ModelGeneration;
    Offer.MessageSequence = MessageSequence;
    Offer.PublicationSha256 = PublicationSha;
    Offer.Scene = Scene;
    const TArray<TSharedPtr<FJsonValue>>* LightValues = nullptr;
    if (!Scene->TryGetArrayField(TEXT("lights"), LightValues)
        || !LightValues
        || !ParseEnvironment(ObjectField(Scene, TEXT("environment")), Offer.Environment))
    {
        RequestRecovery(TEXT("complete scene omitted valid light or environment state"), ModelGeneration, MessageSequence);
        return true;
    }
    TSet<FString> LightIds;
    for (const TSharedPtr<FJsonValue>& Value : *LightValues)
    {
        FSh3dLightDescriptor Light;
        if (!ParseLight(Value.IsValid() ? Value->AsObject() : nullptr, Light)
            || LightIds.Contains(Light.LightId))
        {
            RequestRecovery(TEXT("complete scene contained an invalid or duplicate stable light"), ModelGeneration, MessageSequence);
            return true;
        }
        LightIds.Add(Light.LightId);
        Offer.Lights.Add(MoveTemp(Light));
    }
    const TArray<TSharedPtr<FJsonValue>>* VisualAssets = nullptr;
    const TArray<TSharedPtr<FJsonValue>>* TextureAssets = nullptr;
    const TArray<TSharedPtr<FJsonValue>>* SceneObjects = nullptr;
    const TArray<TSharedPtr<FJsonValue>>* SceneObjectGroups = nullptr;
    const TArray<TSharedPtr<FJsonValue>>* MaterialBindings = nullptr;
    if (!Payload->TryGetArrayField(TEXT("visual_assets"), VisualAssets) || !VisualAssets
        || !Payload->TryGetArrayField(TEXT("texture_assets"), TextureAssets) || !TextureAssets
        || !Payload->TryGetArrayField(TEXT("scene_objects"), SceneObjects) || !SceneObjects
        || !Payload->TryGetArrayField(TEXT("scene_object_groups"), SceneObjectGroups) || !SceneObjectGroups
        || !Payload->TryGetArrayField(TEXT("material_bindings"), MaterialBindings) || !MaterialBindings
        || !ParseInteraction(ObjectField(Payload, TEXT("interaction")), Offer.Interaction))
    {
        RequestRecovery(TEXT("complete scene omitted furniture asset, object, group, or interaction state"), ModelGeneration, MessageSequence);
        return true;
    }
    if (VisualAssets)
    {
        TSet<FString> Identities;
        for (const TSharedPtr<FJsonValue>& Value : *VisualAssets)
        {
            FSh3dVisualAssetDescriptor Asset;
            if (!ParseVisualAsset(Value.IsValid() ? Value->AsObject() : nullptr, Asset, SceneFormatVersion)
                || Identities.Contains(Asset.VisualAssetId))
            {
                RequestRecovery(TEXT("complete scene contained an invalid or duplicate Visual Asset"), ModelGeneration, MessageSequence);
                return true;
            }
            Identities.Add(Asset.VisualAssetId);
            Offer.VisualAssets.Add(MoveTemp(Asset));
        }
    }
    if (TextureAssets)
    {
        TSet<FString> Identities;
        for (const TSharedPtr<FJsonValue>& Value : *TextureAssets)
        {
            FSh3dTextureVisualAssetDescriptor Asset;
            if (!ParseTextureVisualAsset(Value.IsValid() ? Value->AsObject() : nullptr, Asset)
                || Identities.Contains(Asset.TextureAssetId))
            {
                RequestRecovery(TEXT("complete scene contained an invalid or duplicate Texture Visual Asset"), ModelGeneration, MessageSequence);
                return true;
            }
            Identities.Add(Asset.TextureAssetId);
            Offer.TextureAssets.Add(MoveTemp(Asset));
        }
    }
    if (SceneObjects)
    {
        TSet<FString> Identities;
        for (const TSharedPtr<FJsonValue>& Value : *SceneObjects)
        {
            FSh3dSceneObjectDescriptor Object;
            if (!ParseSceneObject(Value.IsValid() ? Value->AsObject() : nullptr, Object)
                || Identities.Contains(Object.SceneObjectId))
            {
                RequestRecovery(TEXT("complete scene contained an invalid or duplicate Scene Object"), ModelGeneration, MessageSequence);
                return true;
            }
            Identities.Add(Object.SceneObjectId);
            Offer.SceneObjects.Add(MoveTemp(Object));
        }
    }
    if (SceneObjectGroups)
    {
        TSet<FString> Identities;
        for (const TSharedPtr<FJsonValue>& Value : *SceneObjectGroups)
        {
            FSh3dSceneObjectGroupDescriptor Group;
            if (!ParseSceneObjectGroup(Value.IsValid() ? Value->AsObject() : nullptr, Group)
                || Identities.Contains(Group.SceneObjectId))
            {
                RequestRecovery(TEXT("complete scene contained an invalid or duplicate Scene Object group"), ModelGeneration, MessageSequence);
                return true;
            }
            Identities.Add(Group.SceneObjectId);
            Offer.SceneObjectGroups.Add(MoveTemp(Group));
        }
    }
    if (MaterialBindings)
    {
        TSet<FString> Identities;
        for (const TSharedPtr<FJsonValue>& Value : *MaterialBindings)
        {
            FSh3dMaterialBindingDescriptor Binding;
            if (!ParseMaterialBinding(Value.IsValid() ? Value->AsObject() : nullptr, Binding, SceneFormatVersion)
                || Identities.Contains(Binding.MaterialBindingId))
            {
                RequestRecovery(TEXT("complete scene contained an invalid or duplicate Material Binding"), ModelGeneration, MessageSequence);
                return true;
            }
            Identities.Add(Binding.MaterialBindingId);
            Offer.MaterialBindings.Add(MoveTemp(Binding));
        }
    }
    for (const TSharedPtr<FJsonValue>& Value : *References)
    {
        const TSharedPtr<FJsonObject> Reference = Value.IsValid() ? Value->AsObject() : nullptr;
        FSh3dLivePayload Mapped;
        if (!ValidateAndCopyPayload(Reference, ModelGeneration, PublicationSha, Mapped, Error)
            || Offer.Payloads.Contains(Mapped.LogicalName))
        {
            RequestRecovery(Error.IsEmpty() ? TEXT("duplicate mapped payload logical name") : Error, ModelGeneration, MessageSequence);
            return true;
        }
        Offer.Payloads.Add(Mapped.LogicalName, MoveTemp(Mapped));
    }
    TSet<FString> VisualAssetIds;
    TMap<FString, int32> VisualAssetSectionCounts;
    for (const FSh3dVisualAssetDescriptor& Asset : Offer.VisualAssets)
    {
        VisualAssetIds.Add(Asset.VisualAssetId);
        VisualAssetSectionCounts.Add(Asset.VisualAssetId, Asset.Sections.Num());
        const FSh3dLivePayload* Geometry = Offer.Payloads.Find(Asset.GeometryFile);
        if (!Geometry || Geometry->Kind != ESh3dMappedPayloadKind::GeometryBin
            || Geometry->PayloadSha256 != Asset.GeometryRevision)
        {
            RequestRecovery(TEXT("Visual Asset geometry did not resolve to one geometry mapping"), ModelGeneration, MessageSequence);
            return true;
        }
    }
    for (const FSh3dSceneObjectDescriptor& Object : Offer.SceneObjects)
    {
        if (!VisualAssetIds.Contains(Object.VisualAssetId))
        {
            RequestRecovery(TEXT("Scene Object referenced an unknown Visual Asset"), ModelGeneration, MessageSequence);
            return true;
        }
    }
    TSet<FString> TextureAssetIds;
    for (const FSh3dTextureVisualAssetDescriptor& Asset : Offer.TextureAssets)
    {
        const FSh3dLivePayload* Texture = Offer.Payloads.Find(Asset.TextureFile);
        if (!Texture || Texture->Kind != ESh3dMappedPayloadKind::TexturePng
            || Texture->PayloadSha256 != Asset.TextureRevision)
        {
            RequestRecovery(TEXT("Texture Visual Asset did not resolve to its PNG mapping"), ModelGeneration, MessageSequence);
            return true;
        }
        TextureAssetIds.Add(Asset.TextureAssetId);
    }
    TMap<FString, FString> SceneObjectAssets;
    for (const FSh3dSceneObjectDescriptor& Object : Offer.SceneObjects)
    {
        SceneObjectAssets.Add(Object.SceneObjectId, Object.VisualAssetId);
    }
    for (const FSh3dMaterialBindingDescriptor& Binding : Offer.MaterialBindings)
    {
        const FString* VisualAssetId = SceneObjectAssets.Find(Binding.SceneObjectId);
        const int32* SectionCount = VisualAssetId
            ? VisualAssetSectionCounts.Find(*VisualAssetId)
            : nullptr;
        if (!SectionCount || Binding.SectionIndex >= static_cast<uint32>(*SectionCount)
            || !Sh3dMaterialRuntime::TexturesAvailable(Binding.State, TextureAssetIds))
        {
            RequestRecovery(TEXT("Material Binding referenced an unknown object, section, or texture"), ModelGeneration, MessageSequence);
            return true;
        }
    }

    FString GeometryName;
    if (!Scene->TryGetStringField(TEXT("geometry_file"), GeometryName)
        || !Offer.Payloads.Contains(GeometryName)
        || Offer.Payloads[GeometryName].Kind != ESh3dMappedPayloadKind::GeometryBin)
    {
        RequestRecovery(TEXT("scene geometry logical name did not resolve exactly once"), ModelGeneration, MessageSequence);
        return true;
    }
    const TArray<TSharedPtr<FJsonValue>>* Materials = nullptr;
    if (Scene->TryGetArrayField(TEXT("materials"), Materials) && Materials)
    {
        for (const TSharedPtr<FJsonValue>& Value : *Materials)
        {
            const TSharedPtr<FJsonObject> Material = Value.IsValid() ? Value->AsObject() : nullptr;
            FString TextureName;
            if (Material.IsValid() && Material->TryGetStringField(TEXT("texture_file"), TextureName)
                && (!Offer.Payloads.Contains(TextureName)
                    || Offer.Payloads[TextureName].Kind != ESh3dMappedPayloadKind::TexturePng))
            {
                RequestRecovery(TEXT("scene texture logical name did not resolve exactly once"), ModelGeneration, MessageSequence);
                return true;
            }
        }
    }
    {
        FScopeLock Lock(&AppliedMutex);
        PendingPublication = TPair<uint64, FString>(ModelGeneration, PublicationSha);
    }
    CompleteScenes.Enqueue(MoveTemp(Offer));
    return true;
}

bool FSh3dLiveBridge::ValidateAndCopyPayload(
    const TSharedPtr<FJsonObject>& Reference,
    uint64 ModelGeneration,
    const FString& PublicationSha256,
    FSh3dLivePayload& OutPayload,
    FString& OutError)
{
#if PLATFORM_WINDOWS
    FString Kind;
    FString MappingName;
    uint16 PayloadFormatVersion = 0;
    uint64 MappedLength = 0;
    uint64 PayloadOffset = 0;
    uint64 PayloadLength = 0;
    if (!Reference.IsValid()
        || !Reference->TryGetStringField(TEXT("logical_name"), OutPayload.LogicalName)
        || OutPayload.LogicalName.IsEmpty()
        || !Reference->TryGetStringField(TEXT("kind"), Kind)
        || !JsonUInt16(Reference, TEXT("payload_format_version"), PayloadFormatVersion)
        || PayloadFormatVersion != Sh3dLiveBridgeProtocol::PayloadFormatVersion
        || !Reference->TryGetStringField(TEXT("mapping_name"), MappingName)
        || MappingName.IsEmpty()
        || !Reference->TryGetStringField(TEXT("mapping_id"), OutPayload.MappingId)
        || !Sh3dLiveBridgeProtocol::IsLowerHex(OutPayload.MappingId, 32)
        || !JsonByteLength(Reference, TEXT("mapped_length"), MappedLength)
        || !JsonByteLength(Reference, TEXT("payload_offset"), PayloadOffset)
        || !JsonByteLength(Reference, TEXT("payload_length"), PayloadLength)
        || !Reference->TryGetStringField(TEXT("payload_sha256"), OutPayload.PayloadSha256)
        || !Sh3dLiveBridgeProtocol::IsLowerHex(OutPayload.PayloadSha256, 64)
        || PayloadOffset != Sh3dLiveBridgeProtocol::MappedHeaderSize
        || PayloadLength > MAX_int32
        || MappedLength != PayloadOffset + PayloadLength)
    {
        OutError = TEXT("mapped payload reference was invalid");
        return false;
    }
    const FString ExpectedMappingName = FString::Printf(
        TEXT("Local\\SweetHome3D.LiveViewport.%s.%s"), *SessionId, *OutPayload.MappingId);
    if (MappingName != ExpectedMappingName)
    {
        OutError = TEXT("mapped payload name did not match its session and mapping identity");
        return false;
    }
    if (Kind == TEXT("geometry_bin"))
    {
        OutPayload.Kind = ESh3dMappedPayloadKind::GeometryBin;
    }
    else if (Kind == TEXT("texture_png"))
    {
        OutPayload.Kind = ESh3dMappedPayloadKind::TexturePng;
    }
    else
    {
        OutError = TEXT("mapped payload kind was unsupported");
        return false;
    }
    OutPayload.PayloadFormatVersion = PayloadFormatVersion;
    HANDLE Mapping = OpenFileMappingW(FILE_MAP_READ, 0, *MappingName);
    if (!Mapping)
    {
        OutError = TEXT("mapped payload was unavailable");
        return false;
    }
    const void* View = MapViewOfFile(Mapping, FILE_MAP_READ, 0, 0, static_cast<SIZE_T>(MappedLength));
    if (!View)
    {
        CloseHandle(Mapping);
        OutError = TEXT("mapped payload could not be opened read-only");
        return false;
    }
    bool bValid = false;
    do
    {
        MEMORY_BASIC_INFORMATION Region = {};
        if (VirtualQuery(View, &Region, sizeof(Region)) == 0 || Region.RegionSize < MappedLength)
        {
            OutError = TEXT("mapped payload view was shorter than its reference");
            break;
        }
        const uint8* Bytes = static_cast<const uint8*>(View);
        FSh3dMappedPayloadHeader Header;
        if (!Sh3dLiveBridgeProtocol::ParseMappedHeader(
                MakeArrayView(Bytes, Sh3dLiveBridgeProtocol::MappedHeaderSize), Header, OutError)
            || !Sh3dLiveBridgeProtocol::ValidateMappedHeader(
                Header,
                OutPayload.Kind,
                PayloadFormatVersion,
                ModelGeneration,
                OutPayload.MappingId,
                PublicationSha256,
                OutPayload.PayloadSha256,
                PayloadLength,
                OutError))
        {
            break;
        }
        FString ActualSha;
        if (!ComputeSha256Impl(Bytes + PayloadOffset, PayloadLength, ActualSha)
            || ActualSha != OutPayload.PayloadSha256)
        {
            OutError = TEXT("mapped payload SHA-256 did not match its reference");
            break;
        }
        OutPayload.Bytes.Append(Bytes + PayloadOffset, static_cast<int32>(PayloadLength));
        bValid = true;
    } while (false);
    UnmapViewOfFile(View);
    CloseHandle(Mapping);
    return bValid;
#else
    OutError = TEXT("live memory mappings are supported only on Windows");
    return false;
#endif
}

bool FSh3dLiveBridge::ValidateFileSnapshotReference(
    const TSharedPtr<FJsonObject>& Reference,
    uint64 ModelGeneration,
    const FString& PublicationSha256,
    FString& OutError,
    FSh3dLiveSceneOffer* OutOffer) const
{
    uint16 FormatVersion = 0;
    uint64 Length = 0;
    FString Name;
    FString ExpectedSha;
    const TSharedPtr<FJsonObject> Publication = ObjectField(Reference, TEXT("publication"));
    uint64 ReferenceGeneration = 0;
    FString ReferencePublicationSha;
    if (!Reference.IsValid()
        || !JsonUInt16(Reference, TEXT("snapshot_format_version"), FormatVersion)
        || FormatVersion != Sh3dLiveBridgeProtocol::SnapshotFormatVersion
        || !ParsePublication(Publication, ReferenceGeneration, ReferencePublicationSha)
        || ReferenceGeneration != ModelGeneration || ReferencePublicationSha != PublicationSha256
        || !Reference->TryGetStringField(TEXT("manifest_name"), Name)
        || !IsSafeManifestBasename(Name)
        || !JsonByteLength(Reference, TEXT("manifest_length"), Length)
        || Length > MAX_int32
        || !Reference->TryGetStringField(TEXT("manifest_sha256"), ExpectedSha)
        || !Sh3dLiveBridgeProtocol::IsLowerHex(ExpectedSha, 64))
    {
        OutError = TEXT("immutable snapshot reference was invalid");
        return false;
    }
    const FString ExpectedName = FString::Printf(
        TEXT("snapshot-%s-%s.json"), *FixedHex64(ModelGeneration), *PublicationSha256);
    if (Name != ExpectedName)
    {
        OutError = TEXT("immutable snapshot name did not match its publication identity");
        return false;
    }
    const FString Root = FPaths::ConvertRelativePathToFull(SessionDirectory);
    const FString Path = FPaths::ConvertRelativePathToFull(FPaths::Combine(Root, Name));
    if (!Path.StartsWith(Root + TEXT("/"), ESearchCase::IgnoreCase)
        && !Path.StartsWith(Root + TEXT("\\"), ESearchCase::IgnoreCase))
    {
        OutError = TEXT("immutable snapshot escaped the trusted session directory");
        return false;
    }
    TArray<uint8> Bytes;
    if (!FFileHelper::LoadFileToArray(Bytes, *Path) || static_cast<uint64>(Bytes.Num()) != Length)
    {
        OutError = TEXT("immutable snapshot was unavailable or truncated");
        return false;
    }
    if (!IsResolvedInsideRoot(Root, Path))
    {
        OutError = TEXT("immutable snapshot resolved outside the trusted session directory");
        return false;
    }
    FString ActualSha;
    if (!ComputeSha256Impl(Bytes.GetData(), Bytes.Num(), ActualSha) || ActualSha != ExpectedSha)
    {
        OutError = TEXT("immutable snapshot SHA-256 did not match its reference");
        return false;
    }
    FUTF8ToTCHAR ManifestText(reinterpret_cast<const ANSICHAR*>(Bytes.GetData()), Bytes.Num());
    TSharedPtr<FJsonObject> Manifest;
    const TSharedRef<TJsonReader<>> Reader = TJsonReaderFactory<>::Create(
        FString(ManifestText.Length(), ManifestText.Get()));
    uint16 ManifestVersion = 0;
    uint32 SceneVersion = 0;
    if (!FJsonSerializer::Deserialize(Reader, Manifest) || !Manifest.IsValid()
        || !JsonUInt16(Manifest, TEXT("snapshot_format_version"), ManifestVersion)
        || ManifestVersion != Sh3dLiveBridgeProtocol::SnapshotFormatVersion
        || !JsonUInt32(Manifest, TEXT("scene_format_version"), SceneVersion)
        || !Sh3dLiveBridgeProtocol::IsSupportedSceneFormat(SceneVersion))
    {
        OutError = TEXT("immutable snapshot manifest JSON or format was invalid");
        return false;
    }
    uint64 ManifestGeneration = 0;
    FString ManifestPublicationSha;
    if (!ParsePublication(
            ObjectField(Manifest, TEXT("publication")),
            ManifestGeneration,
            ManifestPublicationSha)
        || ManifestGeneration != ModelGeneration || ManifestPublicationSha != PublicationSha256)
    {
        OutError = TEXT("immutable snapshot manifest identity did not match its reference");
        return false;
    }
    const TArray<TSharedPtr<FJsonValue>>* Payloads = nullptr;
    if (!Manifest->TryGetArrayField(TEXT("payloads"), Payloads) || !Payloads)
    {
        OutError = TEXT("immutable snapshot omitted its payload table");
        return false;
    }
    TSet<FString> LogicalNames;
    TMap<FString, FString> LogicalKinds;
    TMap<FString, FString> LogicalPayloadShas;
    TMap<FString, FSh3dLivePayload> RecoveredPayloads;
    for (const TSharedPtr<FJsonValue>& Value : *Payloads)
    {
        const TSharedPtr<FJsonObject> Payload = Value.IsValid() ? Value->AsObject() : nullptr;
        FString LogicalName;
        FString Kind;
        FString FileName;
        FString PayloadSha;
        uint16 PayloadVersion = 0;
        uint64 PayloadLength = 0;
        if (!Payload.IsValid()
            || !Payload->TryGetStringField(TEXT("logical_name"), LogicalName)
            || LogicalName.IsEmpty() || LogicalNames.Contains(LogicalName)
            || !Payload->TryGetStringField(TEXT("kind"), Kind)
            || (Kind != TEXT("geometry_bin") && Kind != TEXT("texture_png"))
            || !JsonUInt16(Payload, TEXT("payload_format_version"), PayloadVersion)
            || PayloadVersion != Sh3dLiveBridgeProtocol::PayloadFormatVersion
            || !Payload->TryGetStringField(TEXT("file_name"), FileName)
            || !IsSafeManifestBasename(FileName)
            || !JsonByteLength(Payload, TEXT("payload_length"), PayloadLength)
            || PayloadLength > MAX_int32
            || !Payload->TryGetStringField(TEXT("payload_sha256"), PayloadSha)
            || !Sh3dLiveBridgeProtocol::IsLowerHex(PayloadSha, 64))
        {
            OutError = TEXT("immutable snapshot payload reference was invalid");
            return false;
        }
        const FString Extension = Kind == TEXT("geometry_bin") ? TEXT("bin") : TEXT("png");
        if (FileName != FString::Printf(TEXT("payload-%s.%s"), *PayloadSha, *Extension))
        {
            OutError = TEXT("immutable snapshot payload filename did not match its digest and kind");
            return false;
        }
        const FString PayloadPath = FPaths::ConvertRelativePathToFull(FPaths::Combine(Root, FileName));
        TArray<uint8> PayloadBytes;
        if (!FFileHelper::LoadFileToArray(PayloadBytes, *PayloadPath)
            || static_cast<uint64>(PayloadBytes.Num()) != PayloadLength
            || !IsResolvedInsideRoot(Root, PayloadPath))
        {
            OutError = TEXT("immutable snapshot payload was unavailable, truncated, or escaped its root");
            return false;
        }
        FString ActualPayloadSha;
        if (!ComputeSha256Impl(PayloadBytes.GetData(), PayloadBytes.Num(), ActualPayloadSha)
            || ActualPayloadSha != PayloadSha)
        {
            OutError = TEXT("immutable snapshot payload SHA-256 did not match its reference");
            return false;
        }
        LogicalNames.Add(LogicalName);
        LogicalKinds.Add(LogicalName, Kind);
        LogicalPayloadShas.Add(LogicalName, PayloadSha);
        if (OutOffer)
        {
            FSh3dLivePayload Recovered;
            Recovered.LogicalName = LogicalName;
            Recovered.Kind = Kind == TEXT("geometry_bin")
                ? ESh3dMappedPayloadKind::GeometryBin
                : ESh3dMappedPayloadKind::TexturePng;
            Recovered.PayloadFormatVersion = PayloadVersion;
            Recovered.PayloadSha256 = PayloadSha;
            Recovered.Bytes = MoveTemp(PayloadBytes);
            RecoveredPayloads.Add(LogicalName, MoveTemp(Recovered));
        }
    }
    const TSharedPtr<FJsonObject> Scene = ObjectField(Manifest, TEXT("scene"));
    FString GeometryName;
    double ProtocolVersion = 0.0;
    double Sequence = 0.0;
    double BaseSequence = 0.0;
    const TArray<TSharedPtr<FJsonValue>>* Retained = nullptr;
    if (!Scene.IsValid()
        || !Scene->TryGetNumberField(TEXT("protocol_version"), ProtocolVersion) || ProtocolVersion != SceneVersion
        || !Scene->TryGetNumberField(TEXT("sequence"), Sequence) || Sequence != static_cast<double>(ModelGeneration)
        || !Scene->TryGetNumberField(TEXT("base_sequence"), BaseSequence) || BaseSequence != 0.0
        || !Scene->TryGetArrayField(TEXT("retained_groups"), Retained) || !Retained || Retained->Num() != 0
        || !Scene->TryGetStringField(TEXT("geometry_file"), GeometryName)
        || !LogicalNames.Contains(GeometryName))
    {
        OutError = TEXT("immutable snapshot scene identity or geometry reference was invalid");
        return false;
    }
    const FString* SceneGeometryKind = LogicalKinds.Find(GeometryName);
    if (!SceneGeometryKind || *SceneGeometryKind != TEXT("geometry_bin"))
    {
        OutError = TEXT("immutable snapshot scene geometry did not resolve to a geometry payload");
        return false;
    }
    const TArray<TSharedPtr<FJsonValue>>* LightValues = nullptr;
    FSh3dEnvironmentState Environment;
    TArray<FSh3dLightDescriptor> Lights;
    TSet<FString> LightIds;
    if (!Scene->TryGetArrayField(TEXT("lights"), LightValues)
        || !LightValues
        || !ParseEnvironment(ObjectField(Scene, TEXT("environment")), Environment))
    {
        OutError = TEXT("immutable snapshot omitted valid light or environment state");
        return false;
    }
    for (const TSharedPtr<FJsonValue>& Value : *LightValues)
    {
        FSh3dLightDescriptor Light;
        if (!ParseLight(Value.IsValid() ? Value->AsObject() : nullptr, Light)
            || LightIds.Contains(Light.LightId))
        {
            OutError = TEXT("immutable snapshot stable light was invalid or duplicated");
            return false;
        }
        LightIds.Add(Light.LightId);
        Lights.Add(MoveTemp(Light));
    }

    const TArray<TSharedPtr<FJsonValue>>* VisualAssetValues = nullptr;
    const TArray<TSharedPtr<FJsonValue>>* TextureAssetValues = nullptr;
    const TArray<TSharedPtr<FJsonValue>>* SceneObjectValues = nullptr;
    const TArray<TSharedPtr<FJsonValue>>* SceneObjectGroupValues = nullptr;
    const TArray<TSharedPtr<FJsonValue>>* MaterialBindingValues = nullptr;
    FSh3dSceneInteractionState Interaction;
    if (!Manifest->TryGetArrayField(TEXT("visual_assets"), VisualAssetValues) || !VisualAssetValues
        || !Manifest->TryGetArrayField(TEXT("texture_assets"), TextureAssetValues) || !TextureAssetValues
        || !Manifest->TryGetArrayField(TEXT("scene_objects"), SceneObjectValues) || !SceneObjectValues
        || !Manifest->TryGetArrayField(TEXT("scene_object_groups"), SceneObjectGroupValues) || !SceneObjectGroupValues
        || !Manifest->TryGetArrayField(TEXT("material_bindings"), MaterialBindingValues) || !MaterialBindingValues
        || !ParseInteraction(ObjectField(Manifest, TEXT("interaction")), Interaction))
    {
        OutError = TEXT("immutable snapshot omitted furniture asset, object, group, or interaction state");
        return false;
    }
    TArray<FSh3dVisualAssetDescriptor> VisualAssets;
    TSet<FString> VisualAssetIds;
    for (const TSharedPtr<FJsonValue>& Value : *VisualAssetValues)
    {
        FSh3dVisualAssetDescriptor Asset;
        if (!ParseVisualAsset(Value.IsValid() ? Value->AsObject() : nullptr, Asset, SceneVersion)
            || VisualAssetIds.Contains(Asset.VisualAssetId))
        {
            OutError = TEXT("immutable snapshot Visual Asset was invalid or duplicated");
            return false;
        }
        const FString* GeometryKind = LogicalKinds.Find(Asset.GeometryFile);
        const FString* GeometrySha = LogicalPayloadShas.Find(Asset.GeometryFile);
        if (!GeometryKind || *GeometryKind != TEXT("geometry_bin")
            || !GeometrySha || *GeometrySha != Asset.GeometryRevision)
        {
            OutError = TEXT("immutable snapshot Visual Asset was missing its geometry payload");
            return false;
        }
        VisualAssetIds.Add(Asset.VisualAssetId);
        VisualAssets.Add(MoveTemp(Asset));
    }
    TArray<FSh3dTextureVisualAssetDescriptor> TextureAssets;
    TSet<FString> TextureAssetIds;
    for (const TSharedPtr<FJsonValue>& Value : *TextureAssetValues)
    {
        FSh3dTextureVisualAssetDescriptor Asset;
        if (!ParseTextureVisualAsset(Value.IsValid() ? Value->AsObject() : nullptr, Asset)
            || TextureAssetIds.Contains(Asset.TextureAssetId))
        {
            OutError = TEXT("immutable snapshot Texture Visual Asset was invalid or duplicated");
            return false;
        }
        const FString* TextureKind = LogicalKinds.Find(Asset.TextureFile);
        const FString* TextureSha = LogicalPayloadShas.Find(Asset.TextureFile);
        if (!TextureKind || *TextureKind != TEXT("texture_png")
            || !TextureSha || *TextureSha != Asset.TextureRevision)
        {
            OutError = TEXT("immutable snapshot Texture Visual Asset was missing its PNG payload");
            return false;
        }
        TextureAssetIds.Add(Asset.TextureAssetId);
        TextureAssets.Add(MoveTemp(Asset));
    }
    TArray<FSh3dSceneObjectDescriptor> SceneObjects;
    TSet<FString> SceneObjectIds;
    for (const TSharedPtr<FJsonValue>& Value : *SceneObjectValues)
    {
        FSh3dSceneObjectDescriptor Object;
        if (!ParseSceneObject(Value.IsValid() ? Value->AsObject() : nullptr, Object)
            || SceneObjectIds.Contains(Object.SceneObjectId)
            || !VisualAssetIds.Contains(Object.VisualAssetId))
        {
            OutError = TEXT("immutable snapshot Scene Object was invalid, duplicated, or referenced an unknown Visual Asset");
            return false;
        }
        SceneObjectIds.Add(Object.SceneObjectId);
        SceneObjects.Add(MoveTemp(Object));
    }
    TArray<FSh3dSceneObjectGroupDescriptor> SceneObjectGroups;
    TSet<FString> SceneObjectGroupIds;
    for (const TSharedPtr<FJsonValue>& Value : *SceneObjectGroupValues)
    {
        FSh3dSceneObjectGroupDescriptor Group;
        if (!ParseSceneObjectGroup(Value.IsValid() ? Value->AsObject() : nullptr, Group)
            || SceneObjectGroupIds.Contains(Group.SceneObjectId))
        {
            OutError = TEXT("immutable snapshot Scene Object group was invalid or duplicated");
            return false;
        }
        SceneObjectGroupIds.Add(Group.SceneObjectId);
        SceneObjectGroups.Add(MoveTemp(Group));
    }
    TMap<FString, const FSh3dSceneObjectDescriptor*> ObjectsById;
    TMap<FString, const FSh3dVisualAssetDescriptor*> AssetsById;
    for (const FSh3dSceneObjectDescriptor& Object : SceneObjects)
    {
        ObjectsById.Add(Object.SceneObjectId, &Object);
    }
    for (const FSh3dVisualAssetDescriptor& Asset : VisualAssets)
    {
        AssetsById.Add(Asset.VisualAssetId, &Asset);
    }
    TArray<FSh3dMaterialBindingDescriptor> MaterialBindings;
    TSet<FString> MaterialBindingIds;
    for (const TSharedPtr<FJsonValue>& Value : *MaterialBindingValues)
    {
        FSh3dMaterialBindingDescriptor Binding;
        if (!ParseMaterialBinding(Value.IsValid() ? Value->AsObject() : nullptr, Binding, SceneVersion)
            || MaterialBindingIds.Contains(Binding.MaterialBindingId))
        {
            OutError = TEXT("immutable snapshot Material Binding was invalid or duplicated");
            return false;
        }
        const FSh3dSceneObjectDescriptor* const* Object = ObjectsById.Find(Binding.SceneObjectId);
        const FSh3dVisualAssetDescriptor* const* Asset = Object
            ? AssetsById.Find((*Object)->VisualAssetId)
            : nullptr;
        if (!Asset || Binding.SectionIndex >= static_cast<uint32>((*Asset)->Sections.Num())
            || !Sh3dMaterialRuntime::TexturesAvailable(Binding.State, TextureAssetIds))
        {
            OutError = TEXT("immutable snapshot Material Binding referenced an unknown object, section, or texture");
            return false;
        }
        MaterialBindingIds.Add(Binding.MaterialBindingId);
        MaterialBindings.Add(MoveTemp(Binding));
    }
    if (OutOffer)
    {
        OutOffer->SceneFormatVersion = SceneVersion;
        OutOffer->VisualAssets = MoveTemp(VisualAssets);
        OutOffer->TextureAssets = MoveTemp(TextureAssets);
        OutOffer->SceneObjects = MoveTemp(SceneObjects);
        OutOffer->SceneObjectGroups = MoveTemp(SceneObjectGroups);
        OutOffer->Interaction = MoveTemp(Interaction);
        OutOffer->MaterialBindings = MoveTemp(MaterialBindings);
        OutOffer->Lights = MoveTemp(Lights);
        OutOffer->Environment = Environment;
        OutOffer->ModelGeneration = ModelGeneration;
        OutOffer->PublicationSha256 = PublicationSha256;
        OutOffer->Scene = Scene;
        OutOffer->Payloads = MoveTemp(RecoveredPayloads);
    }
    return true;
}

void FSh3dLiveBridge::QueueViewerMessage(
    const FString& Kind,
    const TSharedRef<FJsonObject>& Payload,
    uint16 ProtocolVersion,
    uint64 ModelGeneration,
    TOptional<uint64> ReplyTo)
{
    TSharedRef<FJsonObject> Message = MakeShared<FJsonObject>();
    Message->SetStringField(TEXT("kind"), Kind);
    Message->SetObjectField(TEXT("payload"), Payload);
    TSharedRef<FJsonObject> Envelope = MakeShared<FJsonObject>();
    Envelope->SetNumberField(TEXT("envelope_version"), Sh3dLiveBridgeProtocol::EnvelopeVersion);
    Envelope->SetNumberField(TEXT("protocol_version"), ProtocolVersion);
    Envelope->SetStringField(TEXT("session_id"), SessionId);
    Envelope->SetStringField(TEXT("model_generation"), FixedHex64(ModelGeneration));
    Envelope->SetStringField(TEXT("message_sequence"), FixedHex64(NextMessageSequence++));
    if (ReplyTo.IsSet())
    {
        Envelope->SetStringField(TEXT("reply_to"), FixedHex64(ReplyTo.GetValue()));
    }
    else
    {
        Envelope->SetField(TEXT("reply_to"), MakeShared<FJsonValueNull>());
    }
    Envelope->SetObjectField(TEXT("message"), Message);
    OutboundJson.Enqueue(SerializeObject(Envelope));
}

void FSh3dLiveBridge::QueueProtocolError(
    const FString& Code,
    const FString& Detail,
    uint64 ModelGeneration,
    TOptional<uint64> ReplyTo)
{
    TSharedRef<FJsonObject> Payload = MakeShared<FJsonObject>();
    const FString WireCode = Code == TEXT("wrong_session")
        ? TEXT("wrong_session")
        : Code == TEXT("wrong_version") || Code == TEXT("protocol_not_selected")
            ? TEXT("wrong_version")
            : Code == TEXT("malformed_frame")
                ? TEXT("malformed_frame")
                : TEXT("invalid_payload");
    Payload->SetStringField(TEXT("code"), WireCode);
    Payload->SetStringField(TEXT("detail"), Detail.Left(512));
    QueueViewerMessage(TEXT("protocol_error"), Payload, bNegotiated ? 1 : 0, ModelGeneration, ReplyTo);
}

void FSh3dLiveBridge::PublishSceneUsable(
    uint64 ModelGeneration,
    const FString& PublicationSha256,
    int32 SectionCount,
    int64 TriangleCount,
    uint64 ReplyToMessageSequence)
{
    {
        FScopeLock Lock(&AppliedMutex);
        Applied.ModelGeneration = ModelGeneration;
        Applied.PublicationSha256 = PublicationSha256;
        Applied.SectionCount = SectionCount;
        Applied.TriangleCount = TriangleCount;
        PendingPublication.Reset();
        RecoveryRequestedGeneration.Reset();
    }
    TSharedRef<FJsonObject> Publication = MakeShared<FJsonObject>();
    Publication->SetStringField(TEXT("model_generation"), FixedHex64(ModelGeneration));
    Publication->SetStringField(TEXT("publication_sha256"), PublicationSha256);
    TSharedRef<FJsonObject> Payload = MakeShared<FJsonObject>();
    Payload->SetObjectField(TEXT("publication"), Publication);
    Payload->SetNumberField(TEXT("section_count"), SectionCount);
    Payload->SetNumberField(TEXT("triangle_count"), static_cast<double>(TriangleCount));
    QueueViewerMessage(TEXT("scene_usable"), Payload, 1, ModelGeneration, ReplyToMessageSequence);
}

void FSh3dLiveBridge::RequestRecovery(
    const FString& Reason,
    uint64 ModelGeneration,
    uint64 ReplyToMessageSequence)
{
    Diagnostics.Enqueue(FString::Printf(TEXT("recovery requested: %s"), *Reason));
    TSharedRef<FJsonObject> Payload = MakeShared<FJsonObject>();
    const FString WireReason = Reason.Contains(TEXT("generation"), ESearchCase::IgnoreCase)
        ? TEXT("missing_generation")
        : Reason.Contains(TEXT("restart"), ESearchCase::IgnoreCase)
            ? TEXT("viewer_restarted")
            : TEXT("invalid_payload");
    Payload->SetStringField(TEXT("reason"), WireReason);
    {
        FScopeLock Lock(&AppliedMutex);
        if (RecoveryRequestedGeneration.IsSet()
            && RecoveryRequestedGeneration.GetValue() == ModelGeneration)
        {
            return;
        }
        RecoveryRequestedGeneration = ModelGeneration;
        PendingPublication.Reset();
        if (Applied.ModelGeneration != 0)
        {
            TSharedRef<FJsonObject> Publication = MakeShared<FJsonObject>();
            Publication->SetStringField(TEXT("model_generation"), FixedHex64(Applied.ModelGeneration));
            Publication->SetStringField(TEXT("publication_sha256"), Applied.PublicationSha256);
            Payload->SetObjectField(TEXT("applied"), Publication);
        }
        else
        {
            Payload->SetField(TEXT("applied"), MakeShared<FJsonValueNull>());
        }
    }
    QueueViewerMessage(TEXT("recovery_requested"), Payload, 1, ModelGeneration, ReplyToMessageSequence);
}

void FSh3dLiveBridge::PublishCameraFeedback(
    uint64 ModelGeneration,
    uint64 SourceCameraSequence,
    const FString& CameraKind,
    const FVector& PositionCm,
    const FVector& Forward,
    const FVector& Up,
    float HorizontalFieldOfViewDegrees)
{
    if (!bNegotiated
        || GetCameraFeedbackMode() != ESh3dCameraFeedbackMode::StandaloneDiagnostic
        || ModelGeneration == 0 || SourceCameraSequence == 0
        || (CameraKind != TEXT("top") && CameraKind != TEXT("observer"))
        || PositionCm.ContainsNaN() || Forward.ContainsNaN() || Up.ContainsNaN()
        || Forward.IsNearlyZero() || Up.IsNearlyZero()
        || !FMath::IsFinite(HorizontalFieldOfViewDegrees)
        || HorizontalFieldOfViewDegrees <= 1.0f || HorizontalFieldOfViewDegrees >= 179.0f)
    {
        return;
    }
    TSharedRef<FJsonObject> Payload = MakeShared<FJsonObject>();
    Payload->SetStringField(TEXT("feedback_sequence"), FixedHex64(NextCameraFeedbackSequence++));
    Payload->SetStringField(TEXT("source_camera_sequence"), FixedHex64(SourceCameraSequence));
    Payload->SetStringField(TEXT("camera_kind"), CameraKind);
    Payload->SetArrayField(TEXT("position_cm"), JsonVector3(PositionCm));
    Payload->SetArrayField(TEXT("forward"), JsonVector3(Forward));
    Payload->SetArrayField(TEXT("up"), JsonVector3(Up));
    Payload->SetNumberField(TEXT("horizontal_field_of_view_degrees"), HorizontalFieldOfViewDegrees);
    QueueViewerMessage(TEXT("camera_feedback"), Payload, 1, ModelGeneration, TOptional<uint64>());
}

void FSh3dLiveBridge::QueueCurrentSceneUsable(uint64 ReplyToMessageSequence)
{
    FAppliedPublication Current;
    {
        FScopeLock Lock(&AppliedMutex);
        Current = Applied;
    }
    if (Current.ModelGeneration != 0)
    {
        PublishSceneUsable(
            Current.ModelGeneration,
            Current.PublicationSha256,
            Current.SectionCount,
            Current.TriangleCount,
            ReplyToMessageSequence);
    }
}
