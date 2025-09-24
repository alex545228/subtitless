-- Create custom types
CREATE TYPE job_status AS ENUM ('pending', 'uploading', 'transcribing', 'processing', 'completed', 'failed');

-- Create fonts table
CREATE TABLE fonts (
    id UUID PRIMARY KEY,
    name VARCHAR(255) NOT NULL,
    file_path TEXT NOT NULL,
    font_family VARCHAR(255) NOT NULL,
    font_style VARCHAR(100) NOT NULL DEFAULT 'normal',
    font_weight INTEGER NOT NULL DEFAULT 400,
    color VARCHAR(7) NOT NULL DEFAULT '#FFFFFF',
    outline_color VARCHAR(7),
    outline_width REAL,
    shadow_offset_x REAL,
    shadow_offset_y REAL,
    shadow_color VARCHAR(7),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- Create jobs table
CREATE TABLE jobs (
    id UUID PRIMARY KEY,
    video_path TEXT NOT NULL,
    output_path TEXT,
    status job_status NOT NULL DEFAULT 'pending',
    progress REAL NOT NULL DEFAULT 0.0,
    error_message TEXT,
    font_id UUID REFERENCES fonts(id),
    transcription_json JSONB,
    subtitle_settings JSONB,
    processing_time_ms BIGINT,
    file_size_bytes BIGINT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- Create indexes
CREATE INDEX idx_jobs_status ON jobs(status);
CREATE INDEX idx_jobs_created_at ON jobs(created_at);
CREATE INDEX idx_fonts_created_at ON fonts(created_at);