use aidoku::alloc::String;
use serde::Deserialize;

#[derive(Deserialize, Debug)]
pub struct ApiChapter {
	pub id: i32,
	pub chapter_name: String,
	pub chapter_slug: String,
	pub created_at: String,
	pub chapter_title: Option<String>,
	// pub chapter_thumbnail: Option<String>,
}
