"""Inferred Source16 bedside support revision, preserving overall dimensions."""

def build_supported_cabinet(api):
    box=api["box"]; wood=api["wood"]; brass=api["brass"]
    dark=api["dark"]; marble=api["marble"]
    box("recessed_bronze_plinth",(0,0,.014),(.728,.45,.028),brass,.003)
    box("low_walnut_bedside_ledge",(0,0,.151),(.76,.49,.258),wood,.006)
    box("raised_drawer_body",(-.10,.012,.406),(.546,.457,.252),wood,.008)
    box("drawer_shadow_gap",(-.10,-.219,.405),(.518,.007,.206),dark,.002)
    box("single_raised_drawer_face",(-.10,-.231,.405),(.519,.021,.210),wood,.005)
    box("vertical_bronze_drawer_pull",(-.10,-.246,.352),(.012,.006,.069),brass,.002)
    box("fine_marble_bedside_cap",(-.10,.009,.530),(.560,.466,.020),marble,.003)
    return {"source":"Inferred physical support correction for p38/p39; not printed metadata",
            "low_ledge_bottom_top_cm":[2.2,28],"drawer_body_bottom_top_cm":[28,53.2],
            "drawer_face_bottom_top_cm":[30,51],"shadow_gap_bottom_top_cm":[30.2,50.8],
            "pull_center_height_cm":35.2,"pull_height_cm":6.9,"marble_cap_top_cm":54,
            "home_dimensions_cm":[75,55,54]}
