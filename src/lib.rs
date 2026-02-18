#![no_std]
use aidoku::{
	Chapter, DeepLinkHandler, DeepLinkResult, FilterValue, Home, HomeComponent, HomeComponentValue,
	HomeLayout, Listing, ListingProvider, Manga, MangaPageResult, MangaStatus, MangaWithChapter,
	Page, PageContent, Result, Source, Viewer,
	alloc::{String, Vec, string::ToString, vec},
	imports::{
		html::{Element, Html},
		net::{Request, TimeUnit, set_rate_limit},
		std::parse_date,
	},
	prelude::*,
};

mod models;
use models::{ApiChapter, SeriesResponse, ApiSeries};

const BASE_URL: &str = "https://luacomic.org";
const API_URL: &str = "https://api.luacomic.org";

struct LuaComic;

impl LuaComic {
	fn get_clean_cover_url(encoded: String) -> String {
		if let Some(start) = encoded.find("url=") {
			let rest = &encoded[start + 4..];
			let end = rest.find('&').unwrap_or(rest.len());
			let url_part = &rest[..end];
			
			let decoded = url_part
				.replace("%3A", ":")
				.replace("%2F", "/")
				.replace("%3F", "?")
				.replace("%3D", "=")
				.replace("%26", "&")
				.replace("%20", " ")
				.replace("%2D", "-");
			
			return decoded;
		}
		encoded
	}

	fn slug_to_title(slug: &str) -> String {
		slug.replace('-', " ")
			.split_whitespace()
			.map(|word| {
				let mut chars = word.chars();
				match chars.next() {
					None => String::new(),
					Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
				}
			})
			.collect::<Vec<String>>()
			.join(" ")
	}

	fn api_series_to_manga(series: ApiSeries) -> Manga {
		Manga {
			key: format!("/series/{}", series.series_slug),
			title: series.title,
			cover: Some(Self::get_clean_cover_url(series.thumbnail)),
			url: Some(format!("{}/series/{}", BASE_URL, series.series_slug)),
			status: match series.status.as_str() {
				"Ongoing" => MangaStatus::Ongoing,
				"Completed" => MangaStatus::Completed,
				"Hiatus" => MangaStatus::Hiatus,
				"Dropped" => MangaStatus::Cancelled,
				_ => MangaStatus::Unknown,
			},
			description: series.description,
			..Default::default()
		}
	}
}

impl Source for LuaComic {
	fn new() -> Self {
		set_rate_limit(2, 1, TimeUnit::Seconds);
		Self
	}

	fn get_search_manga_list(
		&self,
		query: Option<String>,
		page: i32,
		filters: Vec<FilterValue>,
	) -> Result<MangaPageResult> {
		let mut order_by = "latest";
		let mut status = "All";
		
		for filter in filters {
			match filter {
				FilterValue::Sort { id, index, .. } => {
					if id == "orderBy" {
						order_by = match index {
							0 => "latest",
							1 => "title",
							2 => "created_at",
							3 => "total_views",
							_ => "latest",
						};
					}
				}
				FilterValue::Select { id, value, .. } => {
					if id == "status" {
						status = match value.as_str() {
							"Ongoing" => "Ongoing",
							"Completed" => "Completed",
							"Hiatus" => "Hiatus",
							"Dropped" => "Dropped",
							_ => "All",
						};
					} else if id == "sort" {
						order_by = match value.as_str() {
							"Title" => "title",
							"New" => "created_at",
							"Views" => "total_views",
							_ => "latest",
						};
					}
				}
				_ => {}
			}
		}

		let mut url = format!(
			"{}/query?page={}&perPage=20&series_type=Comic&orderBy={}&adult=true&status={}&tags_ids=[]",
			API_URL, page, order_by, status
		);

		if let Some(q) = query {
			url.push_str(&format!("&query_string={}", q));
		}

		let json = Request::get(&url)?
			.header("Referer", "https://luacomic.org/")
			.header("Origin", "https://luacomic.org")
			.json_owned::<SeriesResponse>()?;

		let entries: Vec<Manga> = json.data
			.into_iter()
			.map(Self::api_series_to_manga)
			.collect();

		let has_next_page = json.meta.current_page < json.meta.last_page;

		Ok(MangaPageResult {
			entries,
			has_next_page,
		})
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		let url = format!("{}{}", BASE_URL, manga.key);
		
		if needs_details {
			let html = Request::get(&url)?.html()?;
			manga.title = html.select_first("h1.text-foreground").and_then(|e| e.text()).unwrap_or(manga.title);
			
			let raw_cover = html.select_first("div.rounded.overflow-hidden img").and_then(|e| e.attr("abs:src")).unwrap_or_default();
			manga.cover = Some(Self::get_clean_cover_url(raw_cover));
			
			manga.description = html.select_first("meta[name='description']").and_then(|e| e.attr("content"));
			
			let status_str = html.select_first("span.uppercase").and_then(|e| e.text()).unwrap_or_default();
			manga.status = match status_str.to_lowercase().as_str() {
				"ongoing" => MangaStatus::Ongoing,
				"completed" => MangaStatus::Completed,
				"hiatus" => MangaStatus::Hiatus,
				_ => MangaStatus::Unknown,
			};
			manga.viewer = Viewer::Webtoon;

			if let Some(details_box) = html.select_first("div.space-y-2.rounded.p-5") {
				let author = details_box.select("div.flex.justify-between")
					.into_iter()
					.flatten()
					.filter_map(|div: Element| {
						let label = div.select_first("span.text-muted-foreground:first-child")?.text()?;
						if label.contains("Author") {
							Some(div.select_first("span:last-child")?.text()?)
						} else {
							None
						}
					})
					.next();
				
				if let Some(auth) = author {
					manga.authors = Some(vec![auth]);
				}
			}
		}

		if needs_chapters {
			let slug = manga.key.replace("/series/", "");
			let api_url = format!("{}/chapter/all/{}", API_URL, slug);
			
			if let Ok(response) = Request::get(&api_url)?.json_owned::<Vec<ApiChapter>>() {
				let chapters: Vec<Chapter> = response
					.into_iter()
					.map(|ch| {
						let key = format!("{}/{}", manga.key, ch.chapter_slug);
						let url = format!("{}{}", BASE_URL, key);
						
						let chapter_number = ch.chapter_name
							.to_lowercase()
							.replace("chapter ", "")
							.parse::<f32>()
							.unwrap_or_default();

						let date_str = ch.created_at.split('T').next().unwrap_or("");
						let date_uploaded = parse_date(date_str, "yyyy-MM-dd").unwrap_or_default();

						let title = if let Some(t) = ch.chapter_title {
							if t.is_empty() { 
								Some(ch.chapter_name)
							} else {
								Some(t)
							}
						} else {
							Some(ch.chapter_name)
						};

						Chapter {
							key,
							title,
							chapter_number: Some(chapter_number),
							date_uploaded: Some(date_uploaded as i64),
							url: Some(url),
							locked: ch.price > 0,
							..Default::default()
						}
					})
					.collect();
				
				manga.chapters = Some(chapters);
			}
		}

		Ok(manga)
	}

	fn get_page_list(&self, _manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
		let url = format!("{}{}", BASE_URL, chapter.key);
		let response = Request::get(&url)?.string()?;
		
		let html = Html::parse(response.as_bytes())?;
		
		let mut pages: Vec<Page> = html.select("link[rel='preload'][as='image']")
			.into_iter()
			.flatten()
			.filter_map(|el| {
				let url = el.attr("href")?;
				if url.is_empty() { return None; }
				if url.contains("/uploads/series/") || url.contains("media.luacomic.org") {
					Some(Page {
						content: PageContent::url(Self::get_clean_cover_url(url)),
						..Default::default()
					})
				} else {
					None
				}
			})
			.collect();

		if !pages.is_empty() {
			return Ok(pages);
		}

		let marker = r#""chapter_data":{"images":["#;
		if let Some(start_idx) = response.find(marker) {
			let array_start = start_idx + marker.len();
			if let Some(array_end) = response[array_start..].find("]") {
				let json_array = &response[array_start..array_start + array_end];
				
				pages = json_array.split(',')
					.filter_map(|s: &str| {
						let clean = s.trim().trim_matches('"').replace("\\", "");
						if clean.is_empty() { return None; }
						Some(Page {
							content: PageContent::url(Self::get_clean_cover_url(clean.into())),
							..Default::default()
						})
					})
					.collect();
				if !pages.is_empty() {
					return Ok(pages);
				}
			}
		}

		pages = html.select("div.flex.flex-col.justify-center.items-center > img")
			.into_iter()
			.flatten()
			.filter_map(|el: Element| {
				let url = el.attr("src").unwrap_or_default();
				let data_src = el.attr("data-src").unwrap_or_default();
				
				let final_url = if url.is_empty() || url.starts_with("data:") {
					data_src
				} else {
					url
				};
				
				if final_url.is_empty() { return None; }
				
				Some(Page {
					content: PageContent::url(Self::get_clean_cover_url(final_url)),
					..Default::default()
				})
			})
			.collect();

		Ok(pages)
	}
}

impl Home for LuaComic {
	fn get_home(&self) -> Result<HomeLayout> {
		let html = Request::get(BASE_URL)?.html()?;
		let mut components = Vec::new();

		fn parse_grid(container: Element) -> Vec<Manga> {
			container
				.select("div.grid > div")
				.into_iter()
				.flatten()
				.filter_map(|el: Element| {
					let link = el.select_first("a");
					let url = link?.attr("abs:href")?;
					
					let title = el.select_first("h5")
						.and_then(|e| e.text())
						.or_else(|| {
							url.split("/series/").nth(1).map(LuaComic::slug_to_title)
						})?;
						
					let raw_cover = el.select_first("img")?.attr("abs:src").unwrap_or_default();
					let cover = LuaComic::get_clean_cover_url(raw_cover);
					
					if url.is_empty() || title.is_empty() { return None; }
					
					let key = url.strip_prefix(BASE_URL).unwrap_or(&url).to_string();

					Some(Manga {
						key,
						title,
						cover: Some(cover),
						url: Some(url),
						..Default::default()
					})
				})
				.collect()
		}

		if let Some(sections) = html.select("div.col-span-12.rounded.space-y-4.container") {
			for section in sections {
				let header = section.select_first("h1").and_then(|e| e.text()).unwrap_or_default();
				
				if header.contains("Editor's choice") {
					let entries = parse_grid(section);
					components.push(HomeComponent {
						title: Some("Editor's Choice".into()),
						subtitle: None,
						value: HomeComponentValue::Scroller {
							entries: entries.into_iter().map(Into::into).collect(),
							listing: Some(Listing {
								id: "EditorsChoice".into(),
								name: "Editor's Choice".into(),
								..Default::default()
							})
						},
					});
				} else if header.contains("Latest Updates") {
					let entries = section
						.select("div.grid > div")
						.into_iter()
						.flatten()
						.filter_map(|el: Element| {
							let link = el.select_first("a");
							let manga_url = link?.attr("abs:href")?;
							let manga_title = el.select_first("h5")?.text()?;
							
							let raw_cover = el.select_first("img")?.attr("abs:src").unwrap_or_default();
							let cover = LuaComic::get_clean_cover_url(raw_cover);
							
							if manga_url.is_empty() { return None; }
							
							let manga_key = manga_url.strip_prefix(BASE_URL).unwrap_or(&manga_url).to_string();
							let manga = Manga {
								key: manga_key,
								title: manga_title,
								cover: Some(cover),
								url: Some(manga_url.clone()),
								..Default::default()
							};

							if let Some(chapter_node) = el.select_first("div.space-y-2.pt-2 a") {
								let href = chapter_node.attr("href").unwrap_or_default();
								if !href.is_empty() {
									let chapter_url = chapter_node.attr("abs:href")?;
									let chapter_title = chapter_node.select_first("span").and_then(|e| e.text()).unwrap_or_default();
									let date_str = chapter_node.select_first("span.text-muted-foreground").and_then(|e| e.text()).unwrap_or_default();
									let date_uploaded = parse_date(&date_str, "MM/dd/yyyy").unwrap_or_default();
									
									let chapter_key = chapter_url.strip_prefix(BASE_URL).unwrap_or(&chapter_url).to_string();
									
									let chapter_number = chapter_title
										.to_lowercase()
										.split("chapter ")
										.nth(1)
										.and_then(|s: &str| s.split_whitespace().next())
										.and_then(|s: &str| s.parse::<f32>().ok())
										.unwrap_or_default();

									return Some(MangaWithChapter {
										manga,
										chapter: Chapter {
											key: chapter_key,
											title: Some(chapter_title),
											chapter_number: Some(chapter_number),
											date_uploaded: Some(date_uploaded),
											url: Some(chapter_url),
											..Default::default()
										}
									});
								}
							}
							
							None
						})
						.collect();

					components.push(HomeComponent {
						title: Some("Latest Updates".into()),
						subtitle: None,
						value: HomeComponentValue::MangaChapterList {
							page_size: None,
							entries,
							listing: Some(Listing {
								id: "Latest".into(),
								name: "Latest Updates".into(),
								..Default::default()
							})
						},
					});
				}
			}
		}

		Ok(HomeLayout { components })
	}
}

impl ListingProvider for LuaComic {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		if listing.id.starts_with("Trending") {
			let type_param = match listing.id.as_str() {
				"TrendingDaily" => "daily",
				"TrendingWeekly" => "weekly",
				"TrendingAll" => "all",
				_ => "weekly",
			};
			let url = format!("{}/trending?type={}", API_URL, type_param);
			
			let response = Request::get(&url)?
				.header("Referer", "https://luacomic.org/")
				.header("Origin", "https://luacomic.org")
				.json_owned::<Vec<ApiSeries>>();

			if let Ok(series_list) = response {
				let entries: Vec<Manga> = series_list
					.into_iter()
					.map(LuaComic::api_series_to_manga)
					.collect();
				
				return Ok(MangaPageResult {
					entries,
					has_next_page: false,
				});
			} else {
				return Ok(MangaPageResult::default());
			}
		}

		let sort_index = match listing.id.as_str() {
			"Latest" => 0, // latest
			"EditorsChoice" => 3, // total_views
			_ => 0,
		};
		
		self.get_search_manga_list(
			None, 
			page, 
			vec![FilterValue::Sort { 
				id: "orderBy".into(), 
				index: sort_index, 
				ascending: false 
			}]
		)
	}
}

impl DeepLinkHandler for LuaComic {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		let key = url.strip_prefix(BASE_URL).unwrap_or(&url);
		
		if key.contains("/chapter-") || key.split('/').count() > 3 {
			let parts: Vec<&str> = key.split('/').collect();
			if parts.len() >= 4 && parts[1] == "series" {
				let manga_key = format!("/series/{}", parts[2]);
				let chapter_key = key.to_string();
				return Ok(Some(DeepLinkResult::Chapter {
					manga_key,
					key: chapter_key,
				}));
			}
		} else if key.starts_with("/series/") {
			return Ok(Some(DeepLinkResult::Manga {
				key: key.to_string(),
			}));
		}

		Ok(None)
	}
}

register_source!(LuaComic, Home, ListingProvider, DeepLinkHandler);
