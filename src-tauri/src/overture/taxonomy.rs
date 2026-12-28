//! Categories index Overture taxonomy paths, including a category's children.
//! Skip unsupported classes rather than guessing (a tile shop is not an installer).
pub fn supports(category: &str) -> bool {
    !classes(category).is_empty()
        || category.strip_prefix("market:").is_some_and(|key| {
            key.len() >= 4
                && key.len() <= 100
                && key.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        })
}

pub(super) fn matches(category: &str, label: &str) -> bool {
    if let Some(key) = category.strip_prefix("market:") {
        return key.split('_').all(|k| {
            k.len() >= 3
                && label
                    .split('_')
                    .any(|word| word == k || word.strip_suffix('s') == Some(k))
        });
    }
    classes(category).contains(&label)
}

pub(super) fn classes(category: &str) -> &'static [&'static str] {
    match category {
        "research_institute" => &["research_institute"],
        "university" => &["college_university"],
        "book_publisher" => &["publisher"],
        "tv_production" => &["movie_television_studio"],
        "plumber" => &["plumbing"],
        "hvac" => &["hvac_service"],
        "electrician" => &["electrician"],
        "roofer" => &["ceiling_and_roofing_repair_and_service", "roofing"],
        "carpenter" => &["carpenter"],
        "painter" => &["painting"],
        "gardener" => &["landscaping", "gardener", "lawn_service"],
        "pest_control" => &["pest_control_service"],
        "locksmith" => &["key_and_locksmith"],
        "floorer" => &["flooring_contractor"],
        "glaziery" => &["glass_and_mirror_sales_service"],
        "stonemason" => &[
            "masonry_contractor",
            "masonry_concrete",
            "stone_and_masonry",
        ],
        "welder" => &["welder"],
        "builder" => &["building_contractor"],
        "insulation" => &["insulation_installation"],
        "window_construction" => &["windows_installation"],
        "signmaker" => &["sign_making"],
        "upholsterer" => &["furniture_reupholstery"],
        "printer" => &["printing_service", "commercial_printer"],
        "lawyer" => &["attorney_or_law_firm"],
        "accountant" => &["accountant"],
        "tax_advisor" => &["tax_service"],
        "insurance" => &["insurance_agency"],
        "estate_agent" => &["real_estate_agent"],
        "property_management" => &["property_management"],
        "financial_advisor" => &["financial_advising"],
        "architect" => &["architect"],
        "engineer" => &[
            "engineering_service",
            "civil_engineer",
            "structural_engineer",
        ],
        "surveyor" => &["land_surveying"],
        "advertising_agency" => &["b2b_advertising_and_marketing_service"],
        "employment_agency" => &["employment_agency"],
        "it" => &["information_technology_company"],
        "consulting" => &["business_consulting"],
        "logistics" => &["freight_and_cargo_service", "motor_freight_trucking"],
        "moving_company" => &["mover"],
        "travel_agent" => &["travel_agent"],
        "notary" => &["notary_public"],
        "security" => &["security_service"],
        "telecommunication" => &["telecommunications_company"],
        "coworking" => &["coworking_space", "shared_office_space"],
        "dentist" => &["dental_clinic"],
        "doctors" => &["doctors_office", "primary_care_or_general_clinic"],
        "clinic" => &[
            "primary_care_or_general_clinic",
            "walk_in_clinic",
            "urgent_care_clinic",
        ],
        "pharmacy" => &["pharmacy", "pharmacy_and_drug_store"],
        "veterinary" => &["veterinary_care", "veterinarian"],
        "physiotherapist" => &["physical_therapy"],
        "chiropractor" => &["chiropractic"],
        "optometrist" => &["optometry"],
        "psychotherapist" => &["psychotherapy", "psychology"],
        "podiatrist" => &["podiatry"],
        "nursing_home" => &["assisted_living_facility", "retirement_home"],
        "laboratory" => &["laboratory", "laboratory_testing"],
        "car_repair" => &["automotive_repair", "auto_body_shop"],
        "car" => &["auto_dealer"],
        "tyres" => &["tire_shop", "tire_dealer_and_repair"],
        "car_parts" => &["auto_parts_store"],
        "car_wash" => &["car_wash"],
        "truck_repair" => &["truck_repair"],
        "car_rental" => &["car_rental_service"],
        "driving_school" => &["driving_school"],
        "bicycle" => &[
            "bike_shop",
            "bike_repair",
            "bike_repair_and_maintenance",
            "bicycle_shop",
            "bicycle_store",
            "bicycles",
            "bikes",
        ],
        "motorcycle" => &["motorcycle_dealer", "motorcycle_repair"],
        "restaurant" => &["restaurant"],
        "cafe" => &["cafe", "coffee_shop"],
        "bar" => &["bar"],
        "fast_food" => &["fast_food_restaurant"],
        "bakery" => &["bakery"],
        "butcher" => &["butcher_shop"],
        "caterer" => &["caterer"],
        "brewery" => &["brewery"],
        "winery" => &["winery"],
        "distillery" => &["distillery"],
        "hotel" => &["hotel"],
        "motel" => &["motel"],
        "guest_house" => &["guest_house", "bed_and_breakfast"],
        "hairdresser" => &["hair_salon", "barber"],
        "beauty" => &["beauty_salon"],
        "massage" => &["massage_therapy"],
        "laundry" => &["laundry_service", "laundromat"],
        "dry_cleaning" => &["dry_cleaning"],
        "funeral_directors" => &["funeral_service"],
        "florist" => &["florist"],
        "pet_grooming" => &["pet_groomer"],
        "storage_rental" => &["self_storage_facility"],
        "fitness_centre" => &["gym", "fitness_studio"],
        "childcare" => &["child_care_and_day_care", "day_care_preschool"],
        "hardware" => &["hardware_store"],
        "garden_centre" => &["nursery_and_gardening_store"],
        "furniture" => &["furniture_store"],
        "electronics_repair" => &["electronics_repair_shop"],
        "jewelry" => &["jewelry_store"],
        "supermarket" => &["grocery_store"],
        "convenience" => &["convenience_store"],
        _ => &[],
    }
}
